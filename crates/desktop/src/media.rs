//! The system's media controls (overlay, lock screen, Bluetooth and keyboard media keys): System
//! Media Transport Controls on Windows, through `souvlaki`; MPRIS on Linux, over D-Bus.
//!
//! - **Window handle (Windows):** SMTC is bound to a window. [`MediaConfig::hwnd`] takes the main
//!   window's `HWND` as an integer (with iced/winit: the `Win32WindowHandle::hwnd` of its
//!   `raw-window-handle`, as `isize`). Without one, [`MediaControls::new`] returns
//!   [`MediaError::MissingWindowHandle`] instead of panicking, so create the controls once the
//!   window exists.
//! - **Threading:** create and use it on the UI thread. On Linux D-Bus has a thread of its own:
//!   nothing here waits for it, and without a session bus it is only logged.
//! - Incoming play/pause/next/previous/stop/seek become [`DesktopEvent`]s on the channel given to
//!   [`MediaControls::new`].
//!
//! On other platforms the same API exists and does nothing.

#[cfg(not(target_os = "linux"))]
use crate::{EventSender, NowPlaying};

#[derive(Debug, Clone)]
pub struct MediaConfig {
    /// The main window's `HWND`, as an integer. Required on Windows.
    pub hwnd: Option<isize>,
    /// Name shown by the OS.
    pub display_name: String,
    /// Linux: the MPRIS bus name, after `org.mpris.MediaPlayer2.`.
    pub dbus_name: String,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            hwnd: None,
            display_name: "DeezRust".into(),
            dbus_name: crate::DESKTOP_ID.into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("the media controls need the main window's HWND (MediaConfig::hwnd)")]
    MissingWindowHandle,
    #[error("media controls unavailable: {0}")]
    Platform(String),
}

/// Title with its version, e.g. "Song (Remastered)".
#[cfg(any(windows, target_os = "linux"))]
fn display_title(track: &dz_core::Track) -> String {
    match track.version.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(v) => format!("{} ({})", track.title, v.trim()),
        None => track.title.clone(),
    }
}

#[cfg(target_os = "linux")]
mod linux;

#[cfg(not(target_os = "linux"))]
pub use imp::MediaControls;
#[cfg(target_os = "linux")]
pub use linux::MediaControls;

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::{DesktopEvent, SEEK_STEP};
    use dz_core::Id;
    use souvlaki::{
        MediaControlEvent, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
        SeekDirection,
    };
    use std::time::Duration;

    /// Map an OS media event to ours; `None` for events DeezRust does not handle.
    pub(crate) fn map_event(event: MediaControlEvent) -> Option<DesktopEvent> {
        Some(match event {
            MediaControlEvent::Play => DesktopEvent::Play,
            MediaControlEvent::Pause => DesktopEvent::Pause,
            MediaControlEvent::Toggle => DesktopEvent::TogglePlayPause,
            MediaControlEvent::Next => DesktopEvent::Next,
            MediaControlEvent::Previous => DesktopEvent::Previous,
            MediaControlEvent::Stop => DesktopEvent::Stop,
            MediaControlEvent::Seek(dir) => DesktopEvent::SeekBy {
                forward: dir == SeekDirection::Forward,
                amount: SEEK_STEP,
            },
            MediaControlEvent::SeekBy(dir, amount) => DesktopEvent::SeekBy {
                forward: dir == SeekDirection::Forward,
                amount,
            },
            MediaControlEvent::SetPosition(pos) => DesktopEvent::SeekTo(pos.0),
            _ => return None,
        })
    }

    pub struct MediaControls {
        controls: souvlaki::MediaControls,
        current: Option<Id>,
    }

    impl MediaControls {
        pub fn new(config: MediaConfig, events: EventSender) -> Result<Self, MediaError> {
            let hwnd = config.hwnd.ok_or(MediaError::MissingWindowHandle)?;
            let mut controls = souvlaki::MediaControls::new(PlatformConfig {
                display_name: &config.display_name,
                dbus_name: &config.dbus_name,
                hwnd: Some(hwnd as *mut std::ffi::c_void),
            })
            .map_err(|e| MediaError::Platform(e.to_string()))?;
            controls
                .attach(move |event| {
                    if let Some(event) = map_event(event) {
                        let _ = events.send(event);
                    }
                })
                .map_err(|e| MediaError::Platform(e.to_string()))?;
            Ok(Self {
                controls,
                current: None,
            })
        }

        /// Publish the current track (metadata with cover URL when the track changed) and its
        /// playback state and position. Call on track change, play/pause and seek.
        pub fn set_now_playing(&mut self, np: &NowPlaying) {
            if self.current != Some(np.track.id) {
                let title = display_title(&np.track);
                let artist = np.track.artist_names();
                let cover = np.track.album.cover.url(512);
                let duration = (np.track.duration_secs > 0)
                    .then(|| Duration::from_secs(u64::from(np.track.duration_secs)));
                let result = self.controls.set_metadata(MediaMetadata {
                    title: Some(&title),
                    artist: (!artist.is_empty()).then_some(artist.as_str()),
                    album: (!np.track.album.title.is_empty())
                        .then_some(np.track.album.title.as_str()),
                    cover_url: cover.as_deref(),
                    duration,
                });
                if let Err(e) = result {
                    tracing::debug!("SMTC metadata: {e}");
                }
                self.current = Some(np.track.id);
            }
            self.set_playback(np.playing, np.position_ms);
        }

        /// Update only the play/pause state and position of the current track.
        pub fn set_playback(&mut self, playing: bool, position_ms: u64) {
            let progress = Some(MediaPosition(Duration::from_millis(position_ms)));
            let playback = if playing {
                MediaPlayback::Playing { progress }
            } else {
                MediaPlayback::Paused { progress }
            };
            if let Err(e) = self.controls.set_playback(playback) {
                tracing::debug!("SMTC playback: {e}");
            }
        }

        /// Nothing is playing any more.
        pub fn clear(&mut self) {
            self.current = None;
            let _ = self.controls.set_playback(MediaPlayback::Stopped);
        }
    }

    impl Drop for MediaControls {
        /// souvlaki leaves the controls on the window otherwise.
        fn drop(&mut self) {
            if let Err(e) = self.controls.detach() {
                tracing::debug!("SMTC not detached: {e}");
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::*;

    /// No-op on other platforms.
    pub struct MediaControls;

    impl MediaControls {
        pub fn new(_config: MediaConfig, _events: EventSender) -> Result<Self, MediaError> {
            Ok(Self)
        }

        pub fn set_now_playing(&mut self, _np: &NowPlaying) {}

        pub fn set_playback(&mut self, _playing: bool, _position_ms: u64) {}

        pub fn clear(&mut self) {}
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::imp::map_event;
    use crate::{DesktopEvent, SEEK_STEP};
    use souvlaki::{MediaControlEvent, MediaPosition, SeekDirection};
    use std::time::Duration;

    #[test]
    fn maps_transport_events() {
        assert_eq!(map_event(MediaControlEvent::Play), Some(DesktopEvent::Play));
        assert_eq!(
            map_event(MediaControlEvent::Pause),
            Some(DesktopEvent::Pause)
        );
        assert_eq!(
            map_event(MediaControlEvent::Toggle),
            Some(DesktopEvent::TogglePlayPause)
        );
        assert_eq!(map_event(MediaControlEvent::Next), Some(DesktopEvent::Next));
        assert_eq!(
            map_event(MediaControlEvent::Previous),
            Some(DesktopEvent::Previous)
        );
        assert_eq!(map_event(MediaControlEvent::Stop), Some(DesktopEvent::Stop));
    }

    #[test]
    fn maps_seek_events() {
        assert_eq!(
            map_event(MediaControlEvent::Seek(SeekDirection::Backward)),
            Some(DesktopEvent::SeekBy {
                forward: false,
                amount: SEEK_STEP
            })
        );
        assert_eq!(
            map_event(MediaControlEvent::SeekBy(
                SeekDirection::Forward,
                Duration::from_secs(30)
            )),
            Some(DesktopEvent::SeekBy {
                forward: true,
                amount: Duration::from_secs(30)
            })
        );
        assert_eq!(
            map_event(MediaControlEvent::SetPosition(MediaPosition(
                Duration::from_secs(95)
            ))),
            Some(DesktopEvent::SeekTo(Duration::from_secs(95)))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_hwnd_is_an_error_not_a_panic() {
        let (tx, _rx) = crate::event_channel();
        let result = MediaControls::new(MediaConfig::default(), tx);
        #[cfg(windows)]
        assert!(matches!(result, Err(MediaError::MissingWindowHandle)));
        #[cfg(not(windows))]
        assert!(result.is_ok());
    }
}
