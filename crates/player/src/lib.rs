//! dz-player: DeezRust's playback engine.
//!
//! It knows nothing about Deezer: the app gives it a [`SourceProvider`] that opens a
//! [`Track`](dz_core::model::Track)'s bytes (a decrypted stream, an offline file…), and drives it
//! through a [`Player`] handle. The UI subscribes to [`PlayerEvent`]s.
//!
//! ```no_run
//! use dz_player::{MediaSource, Player, PlayerEvent, SourceError};
//! use dz_core::{model::Track, settings::Audio};
//! use std::sync::Arc;
//!
//! let provider = Arc::new(|track: &Track| -> Result<MediaSource, SourceError> {
//!     Ok(MediaSource::from_file(format!("{}.flac", track.id))?)
//! });
//! let player = Player::new(provider, Audio::default())?;
//! let events = player.subscribe();
//! player.set_queue(vec![Track { id: 1, ..Default::default() }], 0);
//! while let Ok(event) = events.recv() {
//!     if let PlayerEvent::TrackChanged { track, .. } = event {
//!         println!("now playing {:?}", track.map(|t| t.title));
//!     }
//! }
//! # Ok::<(), dz_player::PlayerError>(())
//! ```
//!
//! # How it works
//! - Each playing or pre-loaded track has a decode thread ([symphonia]: MP3, FLAC; also WAV)
//!   that opens the source, decodes and resamples ([rubato]) to the device rate.
//! - The engine thread runs the commands and the queue, joins tracks gaplessly (the next track is
//!   opened ≈ 20 s ahead), crossfades them (equal-power), applies the per-track loudness
//!   normalisation, the 10-band EQ and a limiter, and writes into a lock-free ring.
//! - The device callback ([cpal], WASAPI shared mode on Windows) reads the ring and applies the
//!   volume. Devices can be switched live; an unplugged device falls back to the default one, and
//!   playback returns to it when it is plugged back in.
//!
//! # Limits
//! - WASAPI exclusive mode is not available (cpal does not expose it): `Audio::exclusive_mode`
//!   is ignored and the device's shared-mode format is used.
//! - Crossfades happen on automatic track changes only; `next`/`previous` cut immediately.
//! - Seeking during a crossfade ends it and seeks in the incoming track.
//! - With gapless off and no crossfade, the next track is opened only when the current one ends.
mod decode;
mod dsp;
mod engine;
mod error;
mod output;
mod player;
mod queue;
mod resample;
mod source;
mod stream;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod testutil;

pub use dsp::{
    db_to_linear, equal_power, linear_to_db, normalization_gain_db, perceptual_volume, Biquad,
    EqPreset, Equalizer10, Limiter, EQ_PRESETS, MAX_NORMALIZATION_BOOST_DB,
    MAX_NORMALIZATION_CUT_DB, TARGET_LOUDNESS_LUFS,
};
pub use error::{PlayerError, Result};
pub use output::{
    output_devices, NullCapture, NullOutput, OutputDevice, OutputKind, NULL_DEVICE_NAME,
};
pub use player::{PlaybackState, Player, PlayerEvent, PlayerStatus};
pub use queue::{QueueSnapshot, RepeatMode};
pub use source::{MediaRead, MediaSource, SourceError, SourceProvider};
