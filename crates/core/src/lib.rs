//! dz-core: types shared by every DeezRust crate.
//!
//! - [`model`]: Deezer domain objects (tracks, albums, artists, playlists, podcasts, lyrics…).
//! - [`settings`]: the persisted user settings (theme, audio, Discord RPC, downloads, updates…).
//! - [`paths`]: where DeezRust keeps its config, cache and offline library.

pub mod model;
pub mod paths;
pub mod settings;

pub use model::*;
pub use settings::Settings;
