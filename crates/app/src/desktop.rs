//! DeezRust outside its windows: Discord, the media keys and overlay of Windows, the tray icon,
//! global shortcuts, notifications, starting with Windows and the title bar (dz-desktop).
//!
//! [`Desktop`] lives on the UI thread, as the tray, the shortcuts and the media controls must.
//! [`crate::app`] tells it what plays and what the settings are; what the user does there comes
//! back as [`DesktopEvent`]s. Each part does without the others: one that fails to start is only
//! logged.
use crate::app::Playback;
use crate::i18n::I18n;
use crate::ui::brand;
use dz_core::settings::{AppIcon, System};
use dz_core::{Id, Settings};
use dz_desktop::discord::DiscordPresence;
use dz_desktop::hotkeys::{self, Bindings, Hotkeys, RegisterFailure};
use dz_desktop::media::{MediaConfig, MediaControls};
use dz_desktop::notify::Notifier;
use dz_desktop::titlebar::{self, Applied, TitleBar};
use dz_desktop::tray::{Tray, TrayLabels};
use dz_desktop::{autostart, event_channel, DesktopEvent, EventSender, NowPlaying};
use iced::futures::channel::mpsc::{unbounded, UnboundedReceiver};
use std::time::{Duration, Instant};

/// A position this far from where playback should be is a seek.
const SEEK_MS: u64 = 1_500;
/// The overlay of Windows wants the position from time to time.
const REFRESH: Duration = Duration::from_secs(5);

pub struct Desktop {
    events: EventSender,
    discord: DiscordPresence,
    notifier: Notifier,
    tray: Option<Tray>,
    /// The flavour of the logo the tray shows.
    tray_icon: AppIcon,
    hotkeys: Option<Hotkeys>,
    media: Option<MediaControls>,
    /// The main window, which the media controls belong to.
    hwnd: Option<isize>,
    shown: Option<Shown>,
    /// Something played since there is a track: one that only waits, as at start, is nobody's
    /// business.
    heard: bool,
}

/// What was last told about the playback.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shown {
    track: Option<Id>,
    playing: bool,
    position_ms: u64,
    at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    Nothing,
    Position,
    State,
    Track,
}

impl Shown {
    /// What is new in `now`.
    fn news(&self, now: &Shown) -> News {
        if self.track != now.track {
            return News::Track;
        }
        if self.playing != now.playing {
            return News::State;
        }
        let elapsed = now.at.saturating_duration_since(self.at);
        let ran = if self.playing {
            elapsed.as_millis() as u64
        } else {
            0
        };
        let expected = self.position_ms + ran;
        if now.position_ms.abs_diff(expected) > SEEK_MS || (now.playing && elapsed >= REFRESH) {
            News::Position
        } else {
            News::Nothing
        }
    }
}

fn labels(i18n: I18n) -> TrayLabels {
    let t = |key| i18n.t(key).to_owned();
    TrayLabels {
        play: t("tray.play"),
        pause: t("tray.pause"),
        next: t("player.next"),
        previous: t("player.previous"),
        show_window: t("tray.show"),
        quit: t("tray.quit"),
        nothing_playing: t("player.nothing"),
    }
}

/// The shortcuts other applications already took, for the user.
fn taken(i18n: I18n, failures: &[RegisterFailure]) -> Option<String> {
    if hotkeys::unavailable().is_some() {
        // None can work here, whoever has them: the settings say so.
        return None;
    }
    let keys: Vec<_> = failures.iter().map(|f| f.hotkey.to_string()).collect();
    (!keys.is_empty()).then(|| i18n.tf("error.hotkeys", &[("keys", &keys.join(", "))]))
}

/// Puts DeezRust in the programs Windows starts, or takes it out.
fn start_with_windows(i18n: I18n, on: bool) -> Option<String> {
    let error = autostart::set_enabled(on).err()?;
    Some(i18n.tf("error.autostart", &[("error", &error.to_string())]))
}

/// Whether something played since there is a track, `before` being the last answer.
fn heard(before: bool, track: bool, playing: bool) -> bool {
    track && (before || playing)
}

impl Desktop {
    /// Starts everything but the media controls of Windows, which wait for the main window. Also returns
    /// what the user will do there, and what to tell them now.
    pub fn new(
        settings: &Settings,
        i18n: I18n,
    ) -> (Self, UnboundedReceiver<DesktopEvent>, Vec<String>) {
        let (events, receiver) = event_channel();
        let (forward, stream) = unbounded();
        let forwarding = std::thread::Builder::new()
            .name("deezrust-desktop".into())
            .spawn(move || {
                while let Ok(event) = receiver.recv() {
                    if forward.unbounded_send(event).is_err() {
                        return;
                    }
                }
            });
        if let Err(e) = forwarding {
            tracing::warn!("no tray, media keys or shortcuts: {e}");
        }
        let system = &settings.system;
        let mut problems = Vec::new();
        let tray = Tray::new(labels(i18n), events.clone());
        let tray = tray.map_err(|e| tracing::warn!("no tray icon: {e}")).ok();
        let hotkeys = Hotkeys::new(Bindings::default(), system.global_hotkeys, events.clone());
        let hotkeys = match hotkeys {
            Ok((hotkeys, failures)) => {
                problems.extend(taken(i18n, &failures));
                Some(hotkeys)
            }
            Err(e) => {
                tracing::warn!("no global shortcuts: {e}");
                None
            }
        };
        if system.start_with_windows && !cfg!(debug_assertions) {
            // The executable may have moved since. A development build is not the one to start.
            problems.extend(start_with_windows(i18n, true));
        }
        let mut desktop = Self {
            discord: DiscordPresence::spawn(&settings.discord),
            notifier: Notifier::spawn(system.notifications_on_track_change, None),
            tray,
            // What a new tray shows.
            tray_icon: AppIcon::Signature,
            hotkeys,
            media: None,
            hwnd: None,
            shown: None,
            heard: false,
            events,
        };
        desktop.set_tray_icon(settings.appearance.app_icon);
        // Those of Linux belong to no window.
        if cfg!(not(windows)) {
            desktop.set_media_keys(system.media_keys);
        }
        (desktop, stream, problems)
    }

    /// Where other parts of the app can act as the user does from the tray.
    pub fn sender(&self) -> EventSender {
        self.events.clone()
    }

    /// There is an icon to bring the window back with.
    pub fn has_tray(&self) -> bool {
        self.tray.as_ref().is_some_and(Tray::is_available)
    }

    /// The main window is up.
    pub fn attach(&mut self, hwnd: isize, system: &System) {
        self.hwnd = Some(hwnd);
        self.set_media_keys(system.media_keys);
    }

    fn set_media_keys(&mut self, on: bool) {
        if !on {
            self.media = None;
        } else if self.media.is_none() && (self.hwnd.is_some() || cfg!(not(windows))) {
            let config = MediaConfig {
                hwnd: self.hwnd,
                ..MediaConfig::default()
            };
            match MediaControls::new(config, self.events.clone()) {
                Ok(media) => self.media = Some(media),
                Err(e) => tracing::warn!("no media keys: {e}"),
            }
            // It knows nothing yet: the next update tells it all.
            self.shown = None;
        }
    }

    /// The tray shows the logo in flavour `icon`.
    fn set_tray_icon(&mut self, icon: AppIcon) {
        let Some(tray) = &mut self.tray else {
            return;
        };
        if icon == self.tray_icon {
            return;
        }
        match tray.set_icon_png(brand::tray_png(icon)) {
            Ok(()) => self.tray_icon = icon,
            Err(e) => tracing::warn!("tray icon unchanged: {e}"),
        }
    }

    /// Styles the main window's title bar; `None` until the window is up.
    pub fn style_title_bar(&self, bar: TitleBar) -> Option<Applied> {
        self.hwnd.map(|hwnd| titlebar::apply(hwnd, bar))
    }

    /// Applies what changed in the settings. Returns what to tell the user.
    pub fn apply(&mut self, before: &Settings, now: &Settings, i18n: I18n) -> Vec<String> {
        let mut problems = Vec::new();
        if before.discord != now.discord {
            self.discord.set_settings(&now.discord);
        }
        if before.language != now.language {
            if let Some(tray) = &mut self.tray {
                tray.set_labels(labels(i18n));
            }
        }
        self.set_tray_icon(now.appearance.app_icon);
        let (old, new) = (&before.system, &now.system);
        if old.notifications_on_track_change != new.notifications_on_track_change {
            self.notifier.set_enabled(new.notifications_on_track_change);
        }
        if old.global_hotkeys != new.global_hotkeys {
            if let Some(hotkeys) = &mut self.hotkeys {
                let failures = hotkeys.set_enabled(new.global_hotkeys);
                problems.extend(taken(i18n, &failures));
            }
        }
        if old.media_keys != new.media_keys {
            self.set_media_keys(new.media_keys);
        }
        if old.start_with_windows != new.start_with_windows {
            problems.extend(start_with_windows(i18n, new.start_with_windows));
        }
        problems
    }

    /// Tells what plays to whoever shows it; cheap when nothing is new.
    pub fn update(&mut self, playback: &Playback) {
        let now = Shown {
            track: playback.track.as_ref().map(|t| t.id),
            playing: playback.playing,
            position_ms: playback.position_ms,
            at: Instant::now(),
        };
        let news = match &self.shown {
            Some(shown) => shown.news(&now),
            None => News::Track,
        };
        if news == News::Nothing {
            return;
        }
        self.shown = Some(now);
        if news != News::Position {
            if let Some(tray) = &mut self.tray {
                tray.set_now_playing(playback.track.as_ref(), playback.playing);
            }
        }
        self.heard = heard(self.heard, playback.track.is_some(), playback.playing);
        let Some(track) = &playback.track else {
            self.discord.clear();
            if let Some(media) = &mut self.media {
                media.clear();
            }
            return;
        };
        let playing = NowPlaying {
            track: track.clone(),
            position_ms: playback.position_ms,
            playing: playback.playing,
        };
        if let Some(media) = &mut self.media {
            media.set_now_playing(&playing);
        }
        // Once per track, and not for the one that waits in pause at start.
        if playback.playing {
            self.notifier.track_changed(track);
        }
        if self.heard {
            self.discord.update(playing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_that_waits_since_the_start_is_not_for_discord() {
        assert!(!heard(false, true, false));
        assert!(heard(false, true, true));
        // Paused by the user, it may be shown; not once there was none.
        assert!(heard(true, true, false));
        assert!(!heard(true, false, false));
    }

    #[test]
    fn only_what_changed_is_told() {
        let at = Instant::now();
        let shown = Shown {
            track: Some(1),
            playing: true,
            position_ms: 10_000,
            at,
        };
        let after = |secs, position_ms| Shown {
            position_ms,
            at: at + Duration::from_secs(secs),
            ..shown
        };
        assert_eq!(shown.news(&after(2, 12_100)), News::Nothing);
        assert_eq!(shown.news(&after(2, 60_000)), News::Position);
        assert_eq!(shown.news(&after(2, 0)), News::Position);
        assert_eq!(shown.news(&after(5, 15_000)), News::Position);
        let paused = Shown {
            playing: false,
            ..after(1, 11_000)
        };
        assert_eq!(shown.news(&paused), News::State);
        // Time does not pass in pause.
        let later = Shown {
            at: at + Duration::from_secs(60),
            ..paused
        };
        assert_eq!(paused.news(&later), News::Nothing);
        let next = Shown {
            track: Some(2),
            ..after(1, 0)
        };
        assert_eq!(shown.news(&next), News::Track);
    }
}
