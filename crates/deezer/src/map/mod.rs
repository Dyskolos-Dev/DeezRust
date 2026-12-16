//! Wire JSON → dz-core types.
//!
//! - [`gw`]: the private gateway (`www.deezer.com/ajax/gw-light.php`), UPPER_CASE keys.
//! - [`api`]: the public API (`api.deezer.com`), lower_case keys.
//! - [`page`]: home / explore pages (`page.get`) → sections.
//!
//! Mapping is lenient: an object without an id is skipped, missing fields get defaults.

pub(crate) mod api;
pub(crate) mod gw;
pub(crate) mod page;

use dz_core::{AudioQuality, Picture};

/// Album `TYPE` on the gateway, indexed by its numeric value.
const RELEASE_TYPES: [&str; 5] = ["single", "album", "compile", "ep", "bundle"];

pub(crate) fn release_type(index: u64) -> Option<String> {
    RELEASE_TYPES.get(index as usize).map(|s| (*s).to_owned())
}

/// A picture from an md5 (empty or `"0"` md5s mean "no picture").
pub(crate) fn picture(md5: Option<String>, kind: &str) -> Picture {
    match md5 {
        Some(md5) if md5 != "0" && md5.chars().all(|c| c.is_ascii_hexdigit()) => Picture {
            md5,
            kind: kind.to_owned(),
        },
        _ => Picture::default(),
    }
}

/// The md5 and kind of a CDN picture URL such as
/// `https://cdn-images.dzcdn.net/images/cover/<md5>/250x250-000000-80-0-0.jpg`.
pub(crate) fn picture_from_url(url: &str) -> Option<Picture> {
    let rest = url.split("/images/").nth(1)?;
    let mut parts = rest.split('/');
    let kind = parts.next()?;
    let md5 = parts.next()?;
    if kind.is_empty() || md5.len() < 16 || !md5.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(Picture {
        md5: md5.to_owned(),
        kind: kind.to_owned(),
    })
}

/// Ordering of qualities, worst first.
pub(crate) fn quality_rank(q: AudioQuality) -> u8 {
    match q {
        AudioQuality::Mp3_128 => 0,
        AudioQuality::Mp3_320 => 1,
        AudioQuality::Flac => 2,
    }
}

/// Every quality, best first.
pub(crate) const QUALITIES_DESC: [AudioQuality; 3] = [
    AudioQuality::Flac,
    AudioQuality::Mp3_320,
    AudioQuality::Mp3_128,
];

pub(crate) fn quality_from_format(format: &str) -> Option<AudioQuality> {
    match format {
        "MP3_128" | "MP3_64" | "MP3_MISC" => Some(AudioQuality::Mp3_128),
        "MP3_320" | "MP3_256" => Some(AudioQuality::Mp3_320),
        "FLAC" => Some(AudioQuality::Flac),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn fixture(name: &str) -> serde_json::Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures() {
        assert_eq!(picture(Some("0".into()), "cover"), Picture::default());
        assert_eq!(picture(None, "cover"), Picture::default());
        assert_eq!(picture(Some("abc".into()), "cover").kind, "cover");
        let p = picture_from_url(
            "https://cdn-images.dzcdn.net/images/artist/f2bc007e9133c946ac3c3907ddc5d2ea/56x56-000000-80-0-0.jpg",
        )
        .unwrap();
        assert_eq!(p.kind, "artist");
        assert_eq!(p.md5, "f2bc007e9133c946ac3c3907ddc5d2ea");
        assert!(picture_from_url("https://api.deezer.com/album/302127/image").is_none());
        assert!(
            picture_from_url("https://e-cdns-images.dzcdn.net/images/artist//56x56.jpg").is_none()
        );
    }

    #[test]
    fn qualities() {
        assert_eq!(quality_from_format("FLAC"), Some(AudioQuality::Flac));
        assert_eq!(quality_from_format("MP3_320"), Some(AudioQuality::Mp3_320));
        assert_eq!(quality_from_format("MP4_RA3"), None);
        assert!(quality_rank(AudioQuality::Flac) > quality_rank(AudioQuality::Mp3_320));
        assert_eq!(release_type(3).as_deref(), Some("ep"));
        assert_eq!(release_type(9), None);
    }
}
