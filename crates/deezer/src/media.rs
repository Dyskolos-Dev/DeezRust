//! Media URLs (`media.deezer.com/v1/get_url`), opening tracks and episodes, pictures.

use std::fmt;
use std::time::Duration;

use bytes::Bytes;
use dz_core::{AudioQuality, Episode, Id, Picture, Track};
use serde_json::{json, Value};

use crate::crypto::{StripeCipher, TrackKey};
use crate::error::{Error, Result};
use crate::json::JsonExt;
use crate::map::{quality_from_format, quality_rank, QUALITIES_DESC};
use crate::stream::{EncryptedSource, HttpSource, StreamFormat, TrackStream};
use crate::Session;

const MEDIA_API_URL: &str = "https://media.deezer.com/v1/get_url";
const CIPHER: &str = "BF_CBC_STRIPE";

/// A resolved, short-lived media URL.
///
/// `Debug` hides the URL: it is signed for this account.
#[derive(Clone, PartialEq, Eq)]
pub struct MediaUrl {
    pub url: String,
    /// The quality Deezer gave (may be lower than asked).
    pub quality: AudioQuality,
    /// The id the file belongs to (and the cipher key is derived from). It differs from the
    /// track asked for when Deezer substituted a readable version.
    pub track_id: Id,
    /// True when the file uses the stripe cipher.
    pub encrypted: bool,
}

impl fmt::Debug for MediaUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaUrl")
            .field("url", &"<redacted>")
            .field("quality", &self.quality)
            .field("track_id", &self.track_id)
            .field("encrypted", &self.encrypted)
            .finish()
    }
}

/// Why a `get_url` answer is not a URL.
#[derive(Debug)]
enum MediaFailure {
    /// The track token expired (code 2001): fetch the track again.
    TokenExpired,
    /// The license token was refused: refresh the session.
    License {
        code: i64,
        message: String,
    },
    /// The account or the track has no rights on the formats asked: try lower ones.
    NoRights,
    Other(Error),
}

/// Formats to ask for, best first: no better than `preferred`, allowed by the account, and
/// existing for the track (an empty `available_qualities` means unknown).
pub(crate) fn candidate_formats(
    track: &Track,
    preferred: AudioQuality,
    allowed: &[AudioQuality],
) -> Vec<AudioQuality> {
    QUALITIES_DESC
        .iter()
        .copied()
        .filter(|q| quality_rank(*q) <= quality_rank(preferred))
        .filter(|q| allowed.contains(q))
        .filter(|q| track.available_qualities.is_empty() || track.available_qualities.contains(q))
        .collect()
}

pub(crate) fn media_request(
    license_token: &str,
    track_token: &str,
    formats: &[AudioQuality],
) -> Value {
    let formats: Vec<Value> = formats
        .iter()
        .map(|q| json!({ "cipher": CIPHER, "format": q.api_format() }))
        .collect();
    json!({
        "license_token": license_token,
        "media": [{ "type": "FULL", "formats": formats }],
        "track_tokens": [track_token],
    })
}

fn media_error(err: &Value) -> MediaFailure {
    let code = err.i64_of("code").unwrap_or_default();
    let message = err.str_of("message").unwrap_or_default();
    match code {
        2001 => MediaFailure::TokenExpired,
        // 1002: the license (the offer) does not cover them, 2002: the track does not.
        1002 | 2002 => MediaFailure::NoRights,
        _ if message.to_ascii_lowercase().contains("license") => {
            MediaFailure::License { code, message }
        }
        _ => MediaFailure::Other(Error::Media { code, message }),
    }
}

/// Read a `get_url` answer: `{data: [{media: [{format, cipher: {type}, sources: [{url}]}]}]}`.
fn parse_media_response(v: &Value, track_id: Id) -> std::result::Result<MediaUrl, MediaFailure> {
    if let Some(err) = v.arr_of("errors").first() {
        return Err(media_error(err));
    }
    let entry = v
        .arr_of("data")
        .first()
        .ok_or_else(|| MediaFailure::Other(Error::Decode("get_url without data".to_owned())))?;
    if let Some(err) = entry.arr_of("errors").first() {
        return Err(media_error(err));
    }
    let media = entry.arr_of("media").first().ok_or_else(|| {
        MediaFailure::Other(Error::NotAvailable("no format available".to_owned()))
    })?;
    let format = media.str_of("format").unwrap_or_default();
    let quality = quality_from_format(&format)
        .ok_or_else(|| MediaFailure::Other(Error::Decode(format!("unknown format {format}"))))?;
    let url = media
        .arr_of("sources")
        .iter()
        .find_map(|s| s.str_of("url"))
        .ok_or_else(|| MediaFailure::Other(Error::Decode("get_url without sources".to_owned())))?;
    let cipher = media
        .at(&["cipher", "type"])
        .and_then(crate::json::as_string);
    Ok(MediaUrl {
        url,
        quality,
        track_id,
        encrypted: cipher.as_deref() != Some("NONE"),
    })
}

impl Session {
    /// Resolve the URL of a track's file in `preferred` quality, or the best lower quality the
    /// account and the track allow. Tracks without a track token (from the public API, or
    /// stored) are fetched again first.
    pub async fn media_url(&self, track: &Track, preferred: AudioQuality) -> Result<MediaUrl> {
        let mut info = match track.track_token {
            Some(_) => track.clone(),
            None => self.track(track.id).await?,
        };
        let mut refetched = track.track_token.is_none();
        let mut relicensed = false;
        // Best format still to try: lowered when Deezer refuses it.
        let mut best = preferred;
        loop {
            let allowed = self.allowed_qualities();
            let formats = candidate_formats(&info, best, &allowed);
            if formats.is_empty() {
                return Err(Error::NotAvailable(format!(
                    "no format at or below {preferred:?} for this track and account"
                )));
            }
            let token = info
                .track_token
                .clone()
                .ok_or_else(|| Error::NotAvailable("the track has no track token".to_owned()))?;
            let license = self.license_token().ok_or_else(|| {
                Error::NotAvailable("the account has no streaming license".to_owned())
            })?;
            let resp = self
                .http()
                .post(MEDIA_API_URL)
                .json(&media_request(&license, &token, &formats))
                .timeout(Duration::from_secs(30))
                .send()
                .await?;
            let status = resp.status();
            if status.is_server_error() {
                return Err(Error::Status {
                    status: status.as_u16(),
                    endpoint: "media.deezer.com",
                });
            }
            let v: Value = resp.json().await?;
            match parse_media_response(&v, info.id) {
                Ok(m) => {
                    tracing::debug!(track_id = m.track_id, quality = ?m.quality, "media URL resolved");
                    return Ok(m);
                }
                Err(MediaFailure::TokenExpired) if !refetched => {
                    refetched = true;
                    info = self.track(track.id).await?;
                }
                Err(MediaFailure::NoRights) => match formats.get(1) {
                    Some(lower) => {
                        tracing::debug!(refused = ?formats[0], "no rights, trying lower qualities");
                        best = *lower;
                    }
                    None => {
                        return Err(Error::NotAvailable(
                            "no rights on this track for this account".to_owned(),
                        ))
                    }
                },
                Err(MediaFailure::License { message, .. }) if !relicensed => {
                    tracing::debug!(%message, "license token refused, refreshing the session");
                    relicensed = true;
                    self.refresh().await?;
                }
                Err(MediaFailure::TokenExpired) => {
                    return Err(Error::Media {
                        code: 2001,
                        message: "track token expired".to_owned(),
                    })
                }
                Err(MediaFailure::License { code, message }) => {
                    return Err(Error::Media { code, message })
                }
                Err(MediaFailure::Other(e)) => return Err(e),
            }
        }
    }

    /// Open a track for playback: decrypted bytes, streamed with range requests so seeking
    /// does not download the whole file. See [`TrackStream`] for how to read it.
    pub async fn open_track(&self, track: &Track, quality: AudioQuality) -> Result<TrackStream> {
        let media = self.media_url(track, quality).await?;
        let cipher = media
            .encrypted
            .then(|| StripeCipher::for_track(media.track_id));
        let source = HttpSource::new(self.http().clone(), media.url);
        TrackStream::open(
            Box::new(source),
            cipher,
            Some(StreamFormat::from_quality(media.quality)),
            Some(media.quality),
        )
        .await
    }

    /// The file of a track as Deezer serves it (encrypted), from byte `offset` (to resume a
    /// download), with what is needed to decrypt it later. For dz-offline.
    pub async fn open_encrypted(
        &self,
        track: &Track,
        quality: AudioQuality,
        offset: u64,
    ) -> Result<EncryptedSource> {
        let media = self.media_url(track, quality).await?;
        let key = media.encrypted.then(|| TrackKey::for_track(media.track_id));
        let source = HttpSource::new(self.http().clone(), media.url);
        EncryptedSource::open(&source, media.track_id, media.quality, key, offset).await
    }

    /// Open a podcast episode (a plain, unencrypted file).
    pub async fn open_episode(&self, episode: &Episode) -> Result<TrackStream> {
        let url = match &episode.stream_url {
            Some(url) => url.clone(),
            None => self.episode_url(episode).await?,
        };
        let source = HttpSource::new(self.http().clone(), url);
        TrackStream::open(Box::new(source), None, None, None).await
    }

    /// Find an episode's stream URL on its podcast page.
    async fn episode_url(&self, episode: &Episode) -> Result<String> {
        let mut start = 0;
        loop {
            let page = self
                .podcast_episodes(episode.podcast_id, start, 200)
                .await?;
            if let Some(url) = page
                .items
                .iter()
                .find(|e| e.id == episode.id)
                .and_then(|e| e.stream_url.clone())
            {
                return Ok(url);
            }
            match page.next_start() {
                Some(next) => start = next,
                None => {
                    return Err(Error::NotAvailable(
                        "the episode has no stream URL".to_owned(),
                    ))
                }
            }
        }
    }

    /// Download a picture in `size`×`size` pixels (JPEG), for the app to cache.
    pub async fn fetch_picture(&self, picture: &Picture, size: u32) -> Result<Bytes> {
        let url = picture.url(size).ok_or(Error::NotFound)?;
        self.fetch_image(&url).await
    }

    /// Download any image URL (Deezer CDN or podcast host).
    pub async fn fetch_image(&self, url: &str) -> Result<Bytes> {
        let resp = self
            .http()
            .get(url)
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        let status = resp.status();
        if status.as_u16() == 404 {
            return Err(Error::NotFound);
        }
        if !status.is_success() {
            return Err(Error::Status {
                status: status.as_u16(),
                endpoint: "image CDN",
            });
        }
        Ok(resp.bytes().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixture;
    use AudioQuality::*;

    fn track_with(q: &[AudioQuality]) -> Track {
        Track {
            id: 1,
            available_qualities: q.to_vec(),
            track_token: Some("t".into()),
            ..Default::default()
        }
    }

    #[test]
    fn candidates_respect_preference_account_and_track() {
        let all = [Flac, Mp3_320, Mp3_128];
        assert_eq!(
            candidate_formats(&track_with(&all), Flac, &all),
            [Flac, Mp3_320, Mp3_128]
        );
        assert_eq!(
            candidate_formats(&track_with(&all), Mp3_320, &all),
            [Mp3_320, Mp3_128]
        );
        assert_eq!(
            candidate_formats(&track_with(&all), Flac, &[Mp3_128]),
            [Mp3_128]
        );
        assert_eq!(
            candidate_formats(&track_with(&[Mp3_320, Mp3_128]), Flac, &all),
            [Mp3_320, Mp3_128]
        );
        assert_eq!(
            candidate_formats(&track_with(&[]), Mp3_320, &all),
            [Mp3_320, Mp3_128],
            "unknown formats"
        );
        assert!(candidate_formats(&track_with(&[Flac]), Mp3_128, &all).is_empty());
    }

    #[test]
    fn request_payload() {
        let v = media_request("lic", "tok", &[Flac, Mp3_128]);
        assert_eq!(v["license_token"], "lic");
        assert_eq!(v["track_tokens"], json!(["tok"]));
        assert_eq!(v["media"][0]["type"], "FULL");
        assert_eq!(
            v["media"][0]["formats"],
            json!([{"cipher": "BF_CBC_STRIPE", "format": "FLAC"}, {"cipher": "BF_CBC_STRIPE", "format": "MP3_128"}])
        );
    }

    #[test]
    fn parses_url_and_actual_quality() {
        let m = parse_media_response(&fixture("media_get_url.json"), 3_135_556).unwrap();
        assert_eq!(m.quality, Mp3_320);
        assert!(m.encrypted);
        assert_eq!(m.track_id, 3_135_556);
        assert!(m.url.starts_with("https://cdnt-proxy-a.dzcdn.net/"));
        assert!(!format!("{m:?}").contains("dzcdn"), "Debug hides the URL");
    }

    #[test]
    fn parses_errors() {
        let v = fixture("media_get_url_errors.json");
        assert!(matches!(
            parse_media_response(&v["expired"], 1),
            Err(MediaFailure::TokenExpired)
        ));
        assert!(matches!(
            parse_media_response(&v["no_rights"], 1),
            Err(MediaFailure::NoRights)
        ));
        assert!(matches!(
            parse_media_response(&v["offer"], 1),
            Err(MediaFailure::NoRights)
        ));
        assert!(matches!(
            parse_media_response(&v["license"], 1),
            Err(MediaFailure::License { code: 1000, .. })
        ));
        assert!(matches!(
            parse_media_response(&v["empty_media"], 1),
            Err(MediaFailure::Other(Error::NotAvailable(_)))
        ));
    }
}
