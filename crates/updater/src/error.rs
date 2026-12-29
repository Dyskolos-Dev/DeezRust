use std::time::Duration;

pub type Result<T> = std::result::Result<T, UpdateError>;

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("network error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("GitHub answered HTTP {0}")]
    Status(u16),
    #[error("GitHub rate limit reached, retry in {} s", .retry_after.as_secs())]
    RateLimited { retry_after: Duration },
    #[error("invalid release data: {0}")]
    Parse(String),
    #[error("invalid version `{0}`")]
    Version(String),
    #[error("release {0} has no SHA256SUMS asset")]
    MissingChecksums(String),
    #[error("SHA256SUMS has no entry for {0}")]
    ChecksumEntryMissing(String),
    #[error("checksum mismatch for {file}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not launch the installer: {0}")]
    Launch(std::io::Error),
    #[error("the new version could not take the place of this one: {0}")]
    Replace(std::io::Error),
    #[error("the new version is installed but could not be started: {0}")]
    Relaunch(std::io::Error),
    #[error("this copy of DeezRust is updated by hand")]
    ByHand,
    #[error("no update has been downloaded")]
    NothingToInstall,
}
