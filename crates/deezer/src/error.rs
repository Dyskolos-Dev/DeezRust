//! The crate's error type.
//!
//! No variant ever carries the ARL, the api token, the license token or a signed media URL:
//! HTTP errors are stored without their URL, since gateway URLs hold the api token.

/// Result alias for this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Deezer did not accept the ARL: it is wrong, expired or was revoked (logged out elsewhere).
    #[error("the Deezer ARL is invalid or expired")]
    InvalidArl,
    /// The gateway asked for a signed-in user although the session was valid before.
    #[error("the Deezer session has expired, sign in again")]
    SessionExpired,
    /// Network or HTTP-level failure (the URL is stripped).
    #[error("network error: {0}")]
    Http(reqwest::Error),
    /// An HTTP status Deezer should not answer with.
    #[error("unexpected HTTP status {status} from {endpoint}")]
    Status { status: u16, endpoint: &'static str },
    /// An error the private gateway (gw-light) answered with, e.g. `DATA_ERROR`.
    #[error("Deezer gateway error {code}: {message}")]
    Gateway { code: String, message: String },
    /// An error the public API (api.deezer.com) answered with.
    #[error("Deezer API error {code} ({kind}): {message}")]
    Api {
        code: i64,
        kind: String,
        message: String,
    },
    /// An error the media service answered with (e.g. 2002: no rights on any requested format).
    #[error("Deezer media error {code}: {message}")]
    Media { code: i64, message: String },
    /// The requested object does not exist (or not in the account's country).
    #[error("not found on Deezer")]
    NotFound,
    /// The track or episode cannot be streamed by this account in any allowed quality.
    #[error("not available for streaming: {0}")]
    NotAvailable(String),
    /// A response did not have the shape this client expects.
    #[error("unexpected response from Deezer: {0}")]
    Decode(String),
    /// Local I/O error (stream reading, decryption).
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Self {
        // Gateway URLs carry the api token and media URLs are signed: never keep them.
        Error::Http(err.without_url())
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Error::Decode(err.to_string())
    }
}

impl Error {
    /// True when signing in again (a new ARL) is the only fix.
    pub fn is_auth(&self) -> bool {
        matches!(self, Error::InvalidArl | Error::SessionExpired)
    }

    /// True for failures worth retrying later (network, server errors, rate limits).
    pub fn is_transient(&self) -> bool {
        match self {
            Error::Http(e) => e.is_timeout() || e.is_connect() || e.is_request() || e.is_body(),
            Error::Status { status, .. } => *status == 429 || *status >= 500,
            Error::Api { code, .. } => *code == 4 || *code == 700,
            _ => false,
        }
    }
}
