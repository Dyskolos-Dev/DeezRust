use thiserror::Error;

/// Errors raised by the player. Most of them reach the UI as [`crate::PlayerEvent::Error`]
/// rather than as a `Result`, since playback runs on its own threads.
#[derive(Debug, Error)]
pub enum PlayerError {
    /// The [`crate::SourceProvider`] could not open the track.
    #[error("cannot open the track: {0}")]
    Source(String),
    /// The stream is not a supported format, or is corrupt.
    #[error("cannot decode the track: {0}")]
    Decode(String),
    /// No usable output device, or the device refused the stream.
    #[error("audio output: {0}")]
    Output(String),
    /// The player's threads are gone (the player was dropped or panicked).
    #[error("the player has stopped")]
    Stopped,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = PlayerError> = std::result::Result<T, E>;
