//! dz-offline: listening offline.
//!
//! Downloads are an **in-app encrypted cache**, like the official app: audio is stored
//! AES-256-GCM encrypted in 64 KiB chunks and can only be read back through [`Library::open`],
//! which decrypts on the fly and supports seeking. There is deliberately no export.
//!
//! - [`Library`]: the store and its SQLite index (tracks, downloaded albums/playlists, covers).
//! - [`DownloadManager`]: the persisted download queue, with workers, progress [`Event`]s,
//!   pause/resume/cancel, retry with backoff and collection sync.
//! - [`TrackFetcher`]: what the app implements (on top of dz-deezer) to supply the audio.
mod error;
mod fetch;
mod format;
mod index;
mod keystore;
mod library;
mod manager;
#[cfg(not(windows))]
mod secret_service;
#[cfg(not(windows))]
mod vault;

pub use error::{Error, Result};
pub use fetch::{ByteStream, FetchError, FetchedAudio, TrackFetcher};
pub use format::{EncryptedReader, CHUNK_SIZE};
pub use library::{
    CollectionInfo, CollectionKind, DownloadedTrack, Library, LibraryConfig, OfflineReader,
};
pub use manager::{
    DownloadManager, Event, ItemStatus, ManagerConfig, QueueItem, QueueSnapshot, SyncReport,
    COVER_SIZE,
};
#[cfg(not(windows))]
pub use vault::{Refusal, Vault};
