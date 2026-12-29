//! Notification-area (tray) icon with a transport menu:
//! Play/Pause, Next, Previous, a (disabled) label with the current track, Show window, Quit.
//!
//! Menu clicks and a left click on the icon arrive as [`DesktopEvent`]s
//! (`TogglePlayPause`, `Next`, `Previous`, `ShowWindow`, `Quit`).
//!
//! The icon is the DeezRust logo, one of the PNG variants of `assets/brand/generated/`.
//!
//! Create the [`Tray`] on the UI thread and keep it alive; dropping it removes the icon.
//! On Linux the icon is a StatusNotifierItem (D-Bus), which only shows where something displays
//! those: ask [`Tray::is_available`] before hiding a window in it. On other platforms it does
//! nothing.

use crate::DesktopEvent;
#[cfg(not(target_os = "linux"))]
use crate::EventSender;
use dz_core::Track;

/// Menu texts; pass translated ones (the app has FR/EN) and call [`Tray::set_labels`] when the
/// language changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLabels {
    pub play: String,
    pub pause: String,
    pub next: String,
    pub previous: String,
    pub show_window: String,
    pub quit: String,
    /// The track line when nothing is playing.
    pub nothing_playing: String,
}

impl Default for TrayLabels {
    fn default() -> Self {
        Self {
            play: "Play".into(),
            pause: "Pause".into(),
            next: "Next".into(),
            previous: "Previous".into(),
            show_window: "Show DeezRust".into(),
            quit: "Quit".into(),
            nothing_playing: "Nothing playing".into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TrayError {
    #[error("tray icon unavailable: {0}")]
    Platform(String),
}

pub const ID_PLAY_PAUSE: &str = "dz.play_pause";
pub const ID_NEXT: &str = "dz.next";
pub const ID_PREVIOUS: &str = "dz.previous";
pub const ID_SHOW: &str = "dz.show";
pub const ID_QUIT: &str = "dz.quit";

/// Menu item id → event.
pub fn event_for_menu_id(id: &str) -> Option<DesktopEvent> {
    match id {
        ID_PLAY_PAUSE => Some(DesktopEvent::TogglePlayPause),
        ID_NEXT => Some(DesktopEvent::Next),
        ID_PREVIOUS => Some(DesktopEvent::Previous),
        ID_SHOW => Some(DesktopEvent::ShowWindow),
        ID_QUIT => Some(DesktopEvent::Quit),
        _ => None,
    }
}

/// The text of the "current track" line, kept short enough for a menu.
pub fn track_label(track: Option<&Track>, labels: &TrayLabels) -> String {
    const MAX_CHARS: usize = 60;
    let Some(track) = track else {
        return labels.nothing_playing.clone();
    };
    let artists = track.artist_names();
    let full = if artists.is_empty() {
        track.title.clone()
    } else {
        format!("{} — {artists}", track.title)
    };
    if full.chars().count() > MAX_CHARS {
        let mut cut: String = full.chars().take(MAX_CHARS - 1).collect();
        cut.push('…');
        cut
    } else {
        full
    }
}

pub const ICON_SIZE: u32 = 32;

/// The logo at [`ICON_SIZE`] px, one PNG per icon variant (see `assets/brand/`; regenerate
/// with `cargo run -p deezrust --example gen_brand`).
pub const ICON_SIGNATURE_PNG: &[u8] = include_bytes!("../../../assets/brand/generated/icon-32.png");
pub const ICON_DARK_PNG: &[u8] = include_bytes!("../../../assets/brand/generated/icon-dark-32.png");
pub const ICON_LIGHT_PNG: &[u8] =
    include_bytes!("../../../assets/brand/generated/icon-light-32.png");
pub const ICON_TINTED_PNG: &[u8] =
    include_bytes!("../../../assets/brand/generated/icon-tinted-32.png");

/// The PNG as straight RGBA8 with its width and height. `None` when it is not an 8-bit RGBA
/// PNG, which is what the brand assets are.
pub fn png_to_rgba(png: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some((buf, info.width, info.height))
}

/// The default tray icon: the Signature logo (white glyph on the Rouille squircle) as RGBA8,
/// [`ICON_SIZE`]² pixels.
pub fn default_icon_rgba() -> Vec<u8> {
    png_to_rgba(ICON_SIGNATURE_PNG)
        .map(|(rgba, ..)| rgba)
        .expect("the embedded logo is a valid RGBA PNG")
}

#[cfg(target_os = "linux")]
mod linux;

#[cfg(not(target_os = "linux"))]
pub use imp::Tray;
#[cfg(target_os = "linux")]
pub use linux::Tray;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::{Mutex, Once};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    /// The event handlers of tray-icon can be installed once per process; they send to
    /// whichever [`Tray`] is current.
    static EVENTS: Mutex<Option<EventSender>> = Mutex::new(None);
    static INSTALL: Once = Once::new();

    fn emit(event: DesktopEvent) {
        if let Ok(guard) = EVENTS.lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(event);
            }
        }
    }

    fn install_handlers() {
        INSTALL.call_once(|| {
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(|event: MenuEvent| {
                if let Some(event) = event_for_menu_id(&event.id.0) {
                    emit(event);
                }
            })));
            TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    emit(DesktopEvent::ShowWindow);
                }
            }));
        });
    }

    pub struct Tray {
        icon: TrayIcon,
        play_pause: MenuItem,
        previous: MenuItem,
        next: MenuItem,
        track: MenuItem,
        show: MenuItem,
        quit: MenuItem,
        labels: TrayLabels,
        playing: bool,
        current: Option<Track>,
    }

    impl Tray {
        /// Show the icon. Call on the UI thread.
        pub fn new(labels: TrayLabels, events: EventSender) -> Result<Self, TrayError> {
            let err = |e: &dyn std::fmt::Display| TrayError::Platform(e.to_string());

            let track = MenuItem::with_id("dz.track", &labels.nothing_playing, false, None);
            let previous = MenuItem::with_id(ID_PREVIOUS, &labels.previous, true, None);
            let play_pause = MenuItem::with_id(ID_PLAY_PAUSE, &labels.play, true, None);
            let next = MenuItem::with_id(ID_NEXT, &labels.next, true, None);
            let show = MenuItem::with_id(ID_SHOW, &labels.show_window, true, None);
            let quit = MenuItem::with_id(ID_QUIT, &labels.quit, true, None);

            let menu = Menu::new();
            menu.append_items(&[
                &track,
                &PredefinedMenuItem::separator(),
                &play_pause,
                &next,
                &previous,
                &PredefinedMenuItem::separator(),
                &show,
                &quit,
            ])
            .map_err(|e| err(&e))?;

            let icon =
                Icon::from_rgba(default_icon_rgba(), ICON_SIZE, ICON_SIZE).map_err(|e| err(&e))?;
            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip("DeezRust")
                .with_icon(icon)
                .build()
                .map_err(|e| err(&e))?;

            if let Ok(mut guard) = EVENTS.lock() {
                *guard = Some(events);
            }
            install_handlers();

            Ok(Self {
                icon: tray,
                play_pause,
                previous,
                next,
                track,
                show,
                quit,
                labels,
                playing: false,
                current: None,
            })
        }

        /// The icon can be seen: always here, see the Linux one.
        pub fn is_available(&self) -> bool {
            true
        }

        /// The current track (`None` = nothing playing) and whether it plays: updates the track
        /// line, the Play/Pause label and the tooltip.
        pub fn set_now_playing(&mut self, track: Option<&Track>, playing: bool) {
            self.current = track.cloned();
            self.playing = playing && track.is_some();
            self.refresh();
        }

        /// Swaps the icon for another PNG (an icon variant: [`ICON_DARK_PNG`], ...).
        pub fn set_icon_png(&mut self, png: &[u8]) -> Result<(), TrayError> {
            let err = |e: &dyn std::fmt::Display| TrayError::Platform(e.to_string());
            let (rgba, w, h) = png_to_rgba(png).ok_or_else(|| err(&"not an RGBA PNG"))?;
            let icon = Icon::from_rgba(rgba, w, h).map_err(|e| err(&e))?;
            self.icon.set_icon(Some(icon)).map_err(|e| err(&e))
        }

        /// New (translated) menu texts.
        pub fn set_labels(&mut self, labels: TrayLabels) {
            self.labels = labels;
            self.previous.set_text(&self.labels.previous);
            self.next.set_text(&self.labels.next);
            self.show.set_text(&self.labels.show_window);
            self.quit.set_text(&self.labels.quit);
            self.refresh();
        }

        fn refresh(&mut self) {
            let line = track_label(self.current.as_ref(), &self.labels);
            self.track.set_text(&line);
            self.play_pause.set_text(if self.playing {
                &self.labels.pause
            } else {
                &self.labels.play
            });
            let tooltip = if self.current.is_some() {
                format!("DeezRust — {line}")
            } else {
                "DeezRust".to_string()
            };
            let _ = self.icon.set_tooltip(Some(tooltip));
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            if let Ok(mut guard) = EVENTS.lock() {
                *guard = None;
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::*;

    /// No-op on platforms without a tray in this crate.
    pub struct Tray;

    impl Tray {
        pub fn new(_labels: TrayLabels, _events: EventSender) -> Result<Self, TrayError> {
            Ok(Self)
        }

        pub fn is_available(&self) -> bool {
            false
        }

        pub fn set_now_playing(&mut self, _track: Option<&Track>, _playing: bool) {}

        pub fn set_icon_png(&mut self, _png: &[u8]) -> Result<(), TrayError> {
            Ok(())
        }

        pub fn set_labels(&mut self, _labels: TrayLabels) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dz_core::ArtistRef;

    fn pixel(rgba: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * ICON_SIZE as usize + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    #[test]
    fn default_icon_is_the_logo() {
        let rgba = default_icon_rgba();
        assert_eq!(rgba.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_eq!(
            pixel(&rgba, 0, 0)[3],
            0,
            "the squircle's corner is transparent"
        );
        assert_eq!(pixel(&rgba, 3, 16), [0xFF, 0x4F, 0x1F, 255], "Rouille");
        assert!(
            (0..ICON_SIZE as usize).any(|x| pixel(&rgba, x, 16) == [255, 255, 255, 255]),
            "the white glyph crosses the middle row"
        );
    }

    #[test]
    fn every_variant_is_a_square_rgba_png() {
        for png in [
            ICON_SIGNATURE_PNG,
            ICON_DARK_PNG,
            ICON_LIGHT_PNG,
            ICON_TINTED_PNG,
        ] {
            let (rgba, w, h) = png_to_rgba(png).expect("RGBA PNG");
            assert_eq!((w, h), (ICON_SIZE, ICON_SIZE));
            assert_eq!(rgba.len(), (w * h * 4) as usize);
        }
        assert!(png_to_rgba(b"not a png").is_none());
    }

    #[test]
    fn menu_ids_map_to_events() {
        assert_eq!(
            event_for_menu_id(ID_PLAY_PAUSE),
            Some(DesktopEvent::TogglePlayPause)
        );
        assert_eq!(event_for_menu_id(ID_NEXT), Some(DesktopEvent::Next));
        assert_eq!(event_for_menu_id(ID_PREVIOUS), Some(DesktopEvent::Previous));
        assert_eq!(event_for_menu_id(ID_SHOW), Some(DesktopEvent::ShowWindow));
        assert_eq!(event_for_menu_id(ID_QUIT), Some(DesktopEvent::Quit));
        assert_eq!(event_for_menu_id("dz.track"), None);
    }

    #[test]
    fn track_line() {
        let labels = TrayLabels::default();
        assert_eq!(track_label(None, &labels), "Nothing playing");
        let mut t = Track {
            title: "Around the World".into(),
            artists: vec![ArtistRef {
                name: "Daft Punk".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            track_label(Some(&t), &labels),
            "Around the World — Daft Punk"
        );
        t.title = "x".repeat(100);
        let line = track_label(Some(&t), &labels);
        assert_eq!(line.chars().count(), 60);
        assert!(line.ends_with('…'));
    }
}
