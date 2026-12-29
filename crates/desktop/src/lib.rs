//! dz-desktop: everything that talks to the OS or to other applications.
//!
//! | Module | What |
//! |---|---|
//! | [`discord`] | Discord Rich Presence ("Listening to…") on its own thread |
//! | [`media`] | System media controls and media keys: SMTC on Windows (souvlaki), MPRIS on Linux |
//! | [`tray`] | Notification-area icon with a transport menu (StatusNotifierItem on Linux) |
//! | [`hotkeys`] | Global keyboard shortcuts (Windows and X11) |
//! | [`autostart`] | Start with the session (`HKCU\...\Run` or `~/.config/autostart`, with `--minimized`) |
//! | [`notify`] | Optional toast on track change |
//! | [`titlebar`] | The main window's title bar: theme colours or a Windows 11 material |
//!
//! Everything the user can trigger from outside the app (media keys, tray menu, global hotkeys,
//! SMTC overlay) arrives as a [`DesktopEvent`] on one `std::sync::mpsc` channel: build it with
//! [`event_channel`] and give a clone of the [`EventSender`] to each service.
//!
//! Each service has a Windows and a Linux implementation behind the same API; on other platforms
//! it does nothing, so the crate (and the app) still builds. On Linux everything is D-Bus, from
//! threads of their own: without a session bus, or when nobody answers, a service only logs.
//!
//! # Threading
//! `tray` and `hotkeys` must be created and kept on the thread that runs the UI event loop
//! (Windows delivers their messages through it). `media` must be created on the UI thread too.
//! [`discord::DiscordPresence`] and [`notify::Notifier`] own their threads and can be used from anywhere.

pub mod autostart;
#[cfg(target_os = "linux")]
mod dbus;
pub mod discord;
pub mod hotkeys;
pub mod media;
pub mod notify;
pub mod titlebar;
pub mod tray;

use dz_core::Track;
use std::sync::mpsc;
use std::time::Duration;

/// The name DeezRust goes by on a Linux desktop: `deezrust.desktop`, its icon in the theme, the
/// MPRIS bus name, the tray item and the notifications.
pub const DESKTOP_ID: &str = "deezrust";

/// What is playing right now; the app pushes a fresh one on track change, play/pause and seek.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub track: Track,
    /// Playback position when this value was built.
    pub position_ms: u64,
    pub playing: bool,
}

impl NowPlaying {
    pub fn duration_ms(&self) -> u64 {
        u64::from(self.track.duration_secs) * 1000
    }
}

/// An action requested from outside the app window.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum DesktopEvent {
    Play,
    Pause,
    /// Play/pause toggle (media key, tray, hotkey).
    TogglePlayPause,
    Next,
    Previous,
    Stop,
    /// Jump to an absolute position (SMTC scrub bar).
    SeekTo(Duration),
    /// Relative seek (SMTC fast-forward / rewind buttons).
    SeekBy {
        forward: bool,
        amount: Duration,
    },
    VolumeUp,
    VolumeDown,
    /// Bring the main window to the front (tray click or menu).
    ShowWindow,
    /// Quit the application (tray menu).
    Quit,
    /// The tray icon can be seen from now on, or no longer (Linux: the panel started, the GNOME
    /// extension was turned off...). A window hidden in a tray that went away must come back.
    TrayAvailable(bool),
}

pub type EventSender = mpsc::Sender<DesktopEvent>;
pub type EventReceiver = mpsc::Receiver<DesktopEvent>;

/// The single channel all the services report on.
pub fn event_channel() -> (EventSender, EventReceiver) {
    mpsc::channel()
}

/// Seek step used when the OS only says "forward" / "backward" (SMTC buttons).
pub const SEEK_STEP: Duration = Duration::from_secs(10);
