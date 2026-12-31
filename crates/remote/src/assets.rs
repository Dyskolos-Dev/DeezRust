//! The web app, embedded in the program.
use crate::api::Language;
use crate::{crypto, wire};
use bytes::Bytes;
use dz_core::Picture;
use sha2::{Digest, Sha256};
use std::sync::{LazyLock, OnceLock};

pub struct Asset {
    pub path: &'static str,
    pub kind: &'static str,
    content: &'static [u8],
}

macro_rules! asset {
    ($path:literal, $file:literal, $kind:expr) => {
        Asset {
            path: $path,
            kind: $kind,
            content: include_bytes!(concat!("../web/", $file)),
        }
    };
}

const JS: &str = "text/javascript; charset=utf-8";
const FONT: &str = "font/woff2";
const TEXT: &str = "text/plain; charset=utf-8";

/// The page of the guests of a party: not the one of the remote, which it knows nothing of.
pub const PARTY: &str = "/soiree";

const ASSETS: &[Asset] = &[
    asset!("/", "index.html", "text/html; charset=utf-8"),
    asset!("/soiree", "guest.html", "text/html; charset=utf-8"),
    asset!("/app.css", "app.css", "text/css; charset=utf-8"),
    asset!("/app.js", "app.js", JS),
    asset!("/backdrop.js", "backdrop.js", JS),
    asset!("/boot.js", "boot.js", JS),
    asset!("/browse.js", "browse.js", JS),
    asset!("/colours.js", "colours.js", JS),
    asset!("/crypto.js", "crypto.js", JS),
    asset!("/dom.js", "dom.js", JS),
    asset!("/guest.css", "guest.css", "text/css; charset=utf-8"),
    asset!("/guest.js", "guest.js", JS),
    asset!("/guest-link.js", "guest-link.js", JS),
    asset!("/link.js", "link.js", JS),
    asset!("/party.js", "party.js", JS),
    asset!("/player.js", "player.js", JS),
    asset!("/reorder.js", "reorder.js", JS),
    asset!("/state.js", "state.js", JS),
    asset!("/texts.js", "texts.js", JS),
    asset!(
        "/manifest.json",
        "manifest.json",
        "application/manifest+json"
    ),
    asset!("/icon.svg", "icon.svg", "image/svg+xml"),
    asset!("/icon-180.png", "icon-180.png", "image/png"),
    asset!("/icon-192.png", "icon-192.png", "image/png"),
    asset!("/icon-512.png", "icon-512.png", "image/png"),
    asset!("/flow-base.webp", "flow-base.webp", "image/webp"),
    asset!("/flow-waves.webp", "flow-waves.webp", "image/webp"),
    asset!(
        "/fonts/inter-regular.woff2",
        "fonts/inter-regular.woff2",
        FONT
    ),
    asset!(
        "/fonts/inter-semibold.woff2",
        "fonts/inter-semibold.woff2",
        FONT
    ),
    asset!("/fonts/inter-bold.woff2", "fonts/inter-bold.woff2", FONT),
    asset!("/fonts/inter-black.woff2", "fonts/inter-black.woff2", FONT),
    // Their licences ask to come with every copy: in the program, and for who gets the page.
    asset!("/licenses/inter.txt", "licenses/inter.txt", TEXT),
    asset!("/licenses/lucide.txt", "licenses/lucide.txt", TEXT),
];

/// Tells one version of the web app from another.
pub static BUILD: LazyLock<String> = LazyLock::new(|| {
    let mut hash = Sha256::new();
    ASSETS.iter().for_each(|asset| hash.update(asset.content));
    crypto::hex(&hash.finalize()[..8])
});

pub fn find(path: &str) -> Option<&'static Asset> {
    ASSETS.iter().find(|asset| asset.path == path)
}

impl Asset {
    /// The pages are written in the language of the app, and know their own version.
    pub fn content(&self, language: Language) -> Bytes {
        if !["/", PARTY].contains(&self.path) {
            return Bytes::from_static(self.content);
        }
        String::from_utf8_lossy(self.content)
            .replace("{language}", wire::language(language))
            .replace("{build}", &BUILD)
            .into()
    }
}

/// Draws the picture of a key, as SVG.
type Draw = fn(&str) -> Option<String>;

static DRAWN: OnceLock<Draw> = OnceLock::new();

/// Has the pictures drawn here rather than fetched from Deezer: for the demo, whose music does
/// not exist. `draw` is given the `md5` of a picture.
#[doc(hidden)]
pub fn draw_pictures(draw: Draw) {
    let _ = DRAWN.set(draw);
}

const PICTURES: &str = "/pictures/";

pub fn drawn_picture(picture: &Picture) -> Option<String> {
    DRAWN.get()?;
    (!picture.md5.is_empty()).then(|| format!("{PICTURES}{}", picture.md5))
}

pub fn draw(path: &str) -> Option<String> {
    DRAWN.get()?(path.strip_prefix(PICTURES)?)
}
