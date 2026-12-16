//! The seam between this crate and the Deezer client.
//!
//! dz-offline does not depend on dz-deezer: the app implements [`TrackFetcher`] on top of it
//! (resolving the media URL, streaming and decrypting Deezer's own encryption) and hands the
//! implementation to the [`DownloadManager`](crate::DownloadManager).
use async_trait::async_trait;
use dz_core::{AudioQuality, Picture, Track};
use futures_util::stream::BoxStream;

/// Decrypted audio bytes, in order.
pub type ByteStream = BoxStream<'static, Result<Vec<u8>, FetchError>>;

/// What [`TrackFetcher::fetch`] returns.
pub struct FetchedAudio {
    /// The audio file (MP3/FLAC) as plain bytes. The store encrypts it as it arrives.
    pub stream: ByteStream,
    /// The quality actually served: Deezer may fall back below the requested one.
    pub quality: AudioQuality,
    /// Total size in bytes when known, for progress.
    pub size_hint: Option<u64>,
}

/// A failed fetch. `retryable` tells the download manager whether backing off and trying again
/// makes sense (network error, 5xx, rate limit) or not (track removed, not in the subscription).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct FetchError {
    pub message: String,
    pub retryable: bool,
}

impl FetchError {
    pub fn transient(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }

    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }
}

#[async_trait]
pub trait TrackFetcher: Send + Sync + 'static {
    /// Open the audio of `track` at `quality` (or the closest the account allows).
    async fn fetch(&self, track: &Track, quality: AudioQuality)
        -> Result<FetchedAudio, FetchError>;

    /// Download a picture (JPEG bytes) at `size` x `size` pixels, to cache it for offline pages.
    /// The default does not fetch anything: downloads then have no cached art.
    async fn fetch_cover(
        &self,
        picture: &Picture,
        size: u32,
    ) -> Result<Option<Vec<u8>>, FetchError> {
        let _ = (picture, size);
        Ok(None)
    }
}
