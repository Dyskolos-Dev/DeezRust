//! Error type of the crate.
use dz_core::Id;

use crate::fetch::FetchError;

pub type Result<T, E = Error> = std::result::Result<T, E>;

const MB: u64 = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("offline index error: {0}")]
    Index(#[from] rusqlite::Error),
    #[error("offline index holds invalid data: {0}")]
    Json(#[from] serde_json::Error),
    #[error("track {0} is not downloaded")]
    NotDownloaded(Id),
    #[error("{0} is not in the offline library")]
    NotFound(String),
    #[error("offline file is corrupt or was tampered with: {0}")]
    Corrupt(String),
    #[error(
        "offline library is full: {} MB used, {} MB more needed, limit is {} MB",
        .used / MB, .needed.div_ceil(MB), .limit / MB
    )]
    LimitReached { used: u64, needed: u64, limit: u64 },
    #[error("track {0} cannot be downloaded (not available for this account or region)")]
    Unavailable(Id),
    #[error("encryption key problem: {0}")]
    Key(String),
    /// The key is in the user's keyring, which did not give it: the library is intact and opens
    /// once the keyring does.
    #[cfg(not(windows))]
    #[error("the key of the offline library is out of reach: {0}")]
    Keyring(crate::Refusal),
    #[error("download failed: {0}")]
    Fetch(#[from] FetchError),
    #[error("cannot use this folder for the offline library: {0}")]
    InvalidDestination(String),
    #[error("the download manager is shut down")]
    Shutdown,
}

impl Error {
    pub(crate) fn corrupt(msg: impl Into<String>) -> Self {
        Error::Corrupt(msg.into())
    }

    /// Whether trying the same download again later could succeed.
    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Fetch(e) => e.retryable,
            Error::Io(_) => true,
            _ => false,
        }
    }
}
