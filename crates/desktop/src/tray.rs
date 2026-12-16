//! Notification-area (tray) icon with a transport menu:
//! Play/Pause, Next, Previous, a (disabled) label with the current track, Show window, Quit.
//!
//! Menu clicks and a left click on the icon arrive as [`DesktopEvent`]s
//! (`TogglePlayPause`, `Next`, `Previous`, `ShowWindow`, `Quit`).
//!
//! Create the [`Tray`] on the UI thread and keep it alive; dropping it removes the icon.
//! On other platforms it does nothing.

use crate::{DesktopEvent, EventSender};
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

/// The default tray icon, generated in code: a purple disc (#A238FF, the default accent) with a
/// white play triangle, as RGBA8, [`ICON_SIZE`]² pixels. Edges are anti-aliased.
pub fn default_icon_rgba() -> Vec<u8> {
    let size = ICON_SIZE as usize;
    let mut rgba = vec![0u8; size * size * 4];
    let centre = (size as f32 - 1.0) / 2.0;
    let radius = size as f32 / 2.0 - 0.5;
    // Play triangle (pixel space).
    let tri = [(12.0f32, 8.5f32), (12.0, 23.5), (24.5, 16.0)];
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32, y as f32);
            let dist = ((px - centre).powi(2) + (py - centre).powi(2)).sqrt();
            let coverage = (radius + 0.5 - dist).clamp(0.0, 1.0);
            if coverage <= 0.0 {
                continue;
            }
            let in_triangle = point_in_triangle((px, py), tri);
            let (r, g, b) = if in_triangle {
                (255, 255, 255)
            } else {
                (0xA2, 0x38, 0xFF)
            };
            let i = (y * size + x) * 4;
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = (coverage * 255.0).round() as u8;
        }
    }
    rgba
}

fn point_in_triangle(p: (f32, f32), t: [(f32, f32); 3]) -> bool {
    fn side(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
        (p.0 - b.0) * (a.1 - b.1) - (a.0 - b.0) * (p.1 - b.1)
    }
    let d1 = side(p, t[0], t[1]);
    let d2 = side(p, t[1], t[2]);
    let d3 = side(p, t[2], t[0]);
    let has_neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let has_pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(has_neg && has_pos)
}

pub use imp::Tray;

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

        /// The current track (`None` = nothing playing) and whether it plays: updates the track
        /// line, the Play/Pause label and the tooltip.
        pub fn set_now_playing(&mut self, track: Option<&Track>, playing: bool) {
            self.current = track.cloned();
            self.playing = playing && track.is_some();
            self.refresh();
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

#[cfg(not(windows))]
mod imp {
    use super::*;

    /// No-op on platforms without a tray in this crate.
    pub struct Tray;

    impl Tray {
        pub fn new(_labels: TrayLabels, _events: EventSender) -> Result<Self, TrayError> {
            Ok(Self)
        }

        pub fn set_now_playing(&mut self, _track: Option<&Track>, _playing: bool) {}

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
    fn default_icon_is_a_purple_disc_with_a_white_triangle() {
        let rgba = default_icon_rgba();
        assert_eq!(rgba.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_eq!(pixel(&rgba, 0, 0)[3], 0, "corner is transparent");
        assert_eq!(pixel(&rgba, 6, 16), [0xA2, 0x38, 0xFF, 255]);
        assert_eq!(pixel(&rgba, 16, 16), [255, 255, 255, 255]);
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
