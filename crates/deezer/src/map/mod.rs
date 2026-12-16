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

/// An md5, or the `md5-md5-md5-md5` of a playlist's cover mosaic: the CDN serves both.
fn is_picture_id(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// A picture from an md5 (empty or `"0"` md5s mean "no picture").
pub(crate) fn picture(md5: Option<String>, kind: &str) -> Picture {
    match md5 {
        Some(md5) if md5 != "0" && is_picture_id(&md5) => Picture {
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
    if kind.is_empty() || md5.len() < 16 || !is_picture_id(md5) {
        return None;
    }
    Some(Picture {
        md5: md5.to_owned(),
        kind: kind.to_owned(),
    })
}

/// Readable text from the HTML of biographies and podcast descriptions: tags are dropped (blocks
/// and `<br>` become line breaks) and the usual entities decoded. `None` when nothing is left.
pub(crate) fn plain_text(html: &str) -> Option<String> {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(['<', '&']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let parsed = if rest.starts_with('<') {
            html_tag(rest)
        } else {
            html_entity(rest)
        };
        match parsed {
            Some((text, len)) => {
                out.push_str(&text);
                rest = &rest[len..];
            }
            // A lone `<` or `&`.
            None => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    // At most one blank line in a row, and no stray spaces around the lines.
    let mut text = String::with_capacity(out.len());
    let mut blank = 0;
    for line in out.lines().map(str::trim) {
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !text.is_empty() {
            text.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        text.push_str(line);
    }
    (!text.is_empty()).then_some(text)
}

/// The text a tag at the start of `s` stands for, and the tag's length.
fn html_tag(s: &str) -> Option<(String, usize)> {
    let len = s.find('>')? + 1;
    let inner = &s[1..len - 1];
    let name = inner.trim_start_matches('/');
    if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '!') {
        return None;
    }
    let closing = inner.starts_with('/');
    let name: String = name
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    let text = match (name.to_ascii_lowercase().as_str(), closing) {
        ("br", _) | ("li" | "div", true) => "\n",
        ("p" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4", true) => "\n\n",
        _ => "",
    };
    Some((text.to_owned(), len))
}

/// The character an entity at the start of `s` stands for, and the entity's length.
fn html_entity(s: &str) -> Option<(String, usize)> {
    let end = s.bytes().take(12).position(|b| b == b';')?;
    let name = &s[1..end];
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let num = name.strip_prefix('#')?;
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse().ok()?,
            };
            char::from_u32(code)?
        }
    };
    Some((c.to_string(), end + 1))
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
        assert_eq!(picture(Some("../x".into()), "cover"), Picture::default());
        // A playlist without its own picture has a mosaic of four covers.
        let mosaic = "2b77cee969d662f6145d779a9e8a9152-620d74ccae4cd7ee697566d197c02b9e-6cadef9aaea8678ea3c8bcebbfdd4194-d41d8cd98f00b204e9800998ecf8427e";
        assert_eq!(picture(Some(mosaic.into()), "cover").md5, mosaic);
        let url = format!("https://cdn-images.dzcdn.net/images/cover/{mosaic}/56x56.jpg");
        assert_eq!(picture_from_url(&url).unwrap().md5, mosaic);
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
    fn html_to_text() {
        let text = |s| plain_text(s).unwrap_or_default();
        assert_eq!(
            text("<p>One &amp; two.</p><p>Three<br/>four&#39;s &#x2014; end</p>\n"),
            "One & two.\n\nThree\nfour's \u{2014} end"
        );
        assert_eq!(text("<ul><li>a</li><li>b</li></ul>c"), "a\nb\n\nc");
        assert_eq!(text(r#"see <a href="https://x.y">this</a>"#), "see this");
        assert_eq!(text("plain, 1 < 2 & 3 > 2"), "plain, 1 < 2 & 3 > 2");
        assert_eq!(text("a &unknown; é &"), "a &unknown; é &");
        assert_eq!(
            text("AT&T\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}"),
            "AT&T\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}"
        );
        assert_eq!(plain_text("<p> </p>"), None);
        assert_eq!(plain_text(""), None);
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
