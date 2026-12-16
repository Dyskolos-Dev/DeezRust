//! Lyrics, synced when Deezer has them.
//!
//! Deezer serves lyrics on its GraphQL "pipe" API, which takes a JWT obtained from the ARL. The
//! older gateway method `song.getLyrics` is the fallback.

use std::time::{Duration, Instant};

use dz_core::{Id, LyricLine, Lyrics};
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::json::JsonExt;
use crate::Session;

const AUTH_URL: &str = "https://auth.deezer.com/login/arl";
const PIPE_URL: &str = "https://pipe.deezer.com/api";
/// Deezer's JWTs live longer; renew well before.
const JWT_TTL: Duration = Duration::from_secs(30 * 60);

const LYRICS_QUERY: &str = "query SynchronizedTrackLyrics($trackId: String!) {
  track(trackId: $trackId) {
    id
    lyrics {
      id
      copyright
      text
      writers
      synchronizedLines {
        lrcTimestamp
        line
        milliseconds
        duration
      }
    }
  }
}";

pub(crate) struct Jwt {
    token: String,
    fetched: Instant,
}

impl Session {
    /// The lyrics of a track; `Ok(None)` when Deezer has none, [`Error::NotAvailable`] when the
    /// account's offer does not include them.
    pub async fn lyrics(&self, track_id: Id) -> Result<Option<Lyrics>> {
        match self.pipe_lyrics(track_id).await {
            Ok(found) => Ok(found),
            Err(pipe) => {
                tracing::debug!(error = %pipe, "pipe lyrics failed, trying song.getLyrics");
                let found = match self
                    .gw("song.getLyrics", json!({ "SNG_ID": track_id }))
                    .await
                {
                    Ok(results) => lyrics_from_gw(&results),
                    Err(Error::NotFound) => None,
                    Err(e) => return Err(e),
                };
                match (found, pipe) {
                    (None, e @ Error::NotAvailable(_)) => Err(e),
                    (found, _) => Ok(found),
                }
            }
        }
    }

    async fn jwt(&self, force: bool) -> Result<String> {
        let mut slot = self.inner.jwt.lock().await;
        if let Some(jwt) = slot.as_ref() {
            if !force && jwt.fetched.elapsed() < JWT_TTL {
                return Ok(jwt.token.clone());
            }
        }
        let resp = self
            .http()
            .post(AUTH_URL)
            .query(&[("jo", "p"), ("rto", "c"), ("i", "c")])
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(Error::Status {
                status: resp.status().as_u16(),
                endpoint: "auth.deezer.com",
            });
        }
        let v: Value = resp.json().await?;
        let token = v.str_of("jwt").ok_or(Error::SessionExpired)?;
        *slot = Some(Jwt {
            token: token.clone(),
            fetched: Instant::now(),
        });
        Ok(token)
    }

    async fn pipe_lyrics(&self, track_id: Id) -> Result<Option<Lyrics>> {
        let body = json!({
            "operationName": "SynchronizedTrackLyrics",
            "variables": { "trackId": track_id.to_string() },
            "query": LYRICS_QUERY,
        });
        let mut renewed = false;
        loop {
            let jwt = self.jwt(renewed).await?;
            let resp = self
                .http()
                .post(PIPE_URL)
                .bearer_auth(&jwt)
                .json(&body)
                .timeout(Duration::from_secs(30))
                .send()
                .await?;
            let status = resp.status().as_u16();
            if (status == 401 || status == 403) && !renewed {
                renewed = true;
                continue;
            }
            if !resp.status().is_success() {
                return Err(Error::Status {
                    status,
                    endpoint: "pipe.deezer.com",
                });
            }
            let v: Value = resp.json().await?;
            return lyrics_from_pipe(&v);
        }
    }
}

/// A pipe answer: `{data: {track: {lyrics: {...}}}, errors?}`.
pub(crate) fn lyrics_from_pipe(v: &Value) -> Result<Option<Lyrics>> {
    let lyrics = v.at(&["data", "track", "lyrics"]);
    if lyrics.is_none() {
        if let Some(err) = v.arr_of("errors").first() {
            let message = err.str_of("message").unwrap_or_default();
            let code = err
                .at(&["extensions", "code"])
                .and_then(crate::json::as_string);
            let kind = err.str_of("type").unwrap_or_default();
            if kind == "LyricsContentNotAvailableError" {
                return Err(Error::NotAvailable(message));
            }
            // A track without lyrics is reported as an error by the pipe API.
            if message.to_ascii_lowercase().contains("not found")
                || kind.ends_with("NotFoundError")
                || code.as_deref() == Some("NOT_FOUND")
            {
                return Ok(None);
            }
            return Err(Error::Gateway {
                code: code.unwrap_or_else(|| "PIPE_ERROR".to_owned()),
                message,
            });
        }
        return Ok(None);
    }
    let l = lyrics.expect("checked above");
    let synced: Vec<LyricLine> = l
        .arr_of("synchronizedLines")
        .iter()
        .filter_map(|line| {
            Some(LyricLine {
                start_ms: line.u64_of("milliseconds")?,
                duration_ms: line.u64_of("duration").unwrap_or_default(),
                text: line
                    .field("line")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    Ok(non_empty(Lyrics {
        synced,
        plain: l.str_of("text"),
        copyright: l.str_of("copyright"),
    }))
}

/// `song.getLyrics` results: `LYRICS_TEXT`, `LYRICS_SYNC_JSON`, `LYRICS_COPYRIGHTS`.
pub(crate) fn lyrics_from_gw(results: &Value) -> Option<Lyrics> {
    let synced = results
        .arr_of("LYRICS_SYNC_JSON")
        .iter()
        .filter_map(|line| {
            Some(LyricLine {
                start_ms: line.u64_of("milliseconds")?,
                duration_ms: line.u64_of("duration").unwrap_or_default(),
                text: line
                    .field("line")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    non_empty(Lyrics {
        synced,
        plain: results.str_of("LYRICS_TEXT"),
        copyright: results.str_of("LYRICS_COPYRIGHTS"),
    })
}

fn non_empty(l: Lyrics) -> Option<Lyrics> {
    (!l.synced.is_empty() || l.plain.is_some()).then_some(l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixture;

    #[test]
    fn pipe_synced_lyrics() {
        let l = lyrics_from_pipe(&fixture("pipe_lyrics.json"))
            .unwrap()
            .unwrap();
        assert_eq!(l.synced.len(), 3);
        assert_eq!(l.synced[0].start_ms, 12_340);
        assert_eq!(l.synced[0].duration_ms, 2_100);
        assert_eq!(l.synced[0].text, "Work it");
        assert_eq!(l.synced[2].text, "", "instrumental gap kept");
        assert!(l.plain.as_deref().unwrap().starts_with("Work it"));
        assert_eq!(l.copyright.as_deref(), Some("Fixture Music Publishing"));
    }

    #[test]
    fn pipe_without_lyrics() {
        let none = json!({"data": {"track": {"id": "1", "lyrics": null}}});
        assert_eq!(lyrics_from_pipe(&none).unwrap(), None);
        let err = json!({"data": {"track": null}, "errors": [{"message": "Lyrics not found", "path": ["track", "lyrics"]}]});
        assert_eq!(lyrics_from_pipe(&err).unwrap(), None);
        let err = json!({"data": {"track": {"id": "1", "lyrics": null}}, "errors": [{
            "message": "Lyrics content is not available with your offer",
            "type": "LyricsContentNotAvailableError",
            "path": ["track", "lyrics", "text"],
        }]});
        assert!(matches!(
            lyrics_from_pipe(&err),
            Err(Error::NotAvailable(_))
        ));
        let err = json!({"errors": [{"message": "Unauthorized", "extensions": {"code": "UNAUTHORIZED"}}]});
        assert!(lyrics_from_pipe(&err).is_err());
    }

    #[test]
    fn gateway_lyrics() {
        let v = fixture("gw_lyrics.json");
        let l = lyrics_from_gw(&v["results"]).unwrap();
        assert_eq!(
            l.synced.len(),
            2,
            "the entry without a timestamp is dropped"
        );
        assert_eq!(l.synced[1].start_ms, 15_000);
        assert_eq!(l.plain.as_deref(), Some("Work it\nMake it"));
        assert_eq!(l.copyright.as_deref(), Some("Fixture Music Publishing"));
        assert!(lyrics_from_gw(&json!({})).is_none());
        let plain_only = lyrics_from_gw(&json!({"LYRICS_TEXT": "la la"})).unwrap();
        assert!(plain_only.synced.is_empty());
    }
}
