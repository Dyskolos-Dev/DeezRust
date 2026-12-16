//! dz-deezer: DeezRust's Deezer client, the only crate that talks to Deezer.
//!
//! - **Session** — [`Session::from_arl`] signs in with the user's ARL cookie, reads the account
//!   (`deezer.getUserData`: api token, license token, allowed formats, country) and renews the
//!   api token when the gateway asks. [`Session::state`] / [`Session::from_state`] let the app
//!   persist and restore it.
//! - **Catalogue** — home / explore pages, search, albums, artists, playlists, podcasts, mixes
//!   (Flow, artist and track mixes, radios; see [`MixKind`]), recommendations, lyrics.
//! - **Library** — favourites, own playlists, listening history, listen logging.
//! - **Media** — [`Session::media_url`] with quality fallback, [`Session::open_track`] (a
//!   decrypted, seekable [`TrackStream`]), [`Session::open_encrypted`] and the [`crypto`] module
//!   for dz-offline, [`Session::open_episode`], pictures.
//!
//! Everything returns dz-core types. The ARL, the api / license tokens and signed media URLs
//! are never logged nor shown by `Debug`.
//!
//! The private API is undocumented: this is an unofficial client, see the project README.

mod catalog;
pub mod crypto;
mod error;
mod json;
mod library;
mod lyrics;
mod map;
mod media;
pub mod mix;
mod session;
mod stream;

pub use catalog::Page;
pub use crypto::{
    decrypt_chunk, DecryptingReader, StripeCipher, StripeDecryptor, TrackKey, CHUNK_SIZE,
};
pub use error::{Error, Result};
pub use library::{Favorite, PlaylistEdit};
pub use media::MediaUrl;
pub use mix::MixKind;
pub use session::{Session, SessionState};
pub use stream::{EncryptedSource, StreamFormat, TrackStream};
