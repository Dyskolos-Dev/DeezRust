//! Global keyboard shortcuts (work while the app is in the background).
//!
//! Default bindings: `Ctrl+Alt+Space` play/pause, `Ctrl+Alt+Right` / `Left` next / previous,
//! `Ctrl+Alt+Up` / `Down` volume. They are configurable ([`Bindings`], saved as strings such as
//! `"Ctrl+Alt+Right"`) and can be switched on and off live ([`Hotkeys::set_enabled`]).
//!
//! The text format is parsed by [`Hotkey`]'s `FromStr` on every platform (so it is testable
//! anywhere). They are registered with the OS on Windows and on X11. Wayland keeps the keyboard to
//! the focused window: there every shortcut comes back as a [`RegisterFailure`] and
//! [`unavailable`] says why. Elsewhere [`Hotkeys`] is a no-op.
//!
//! [`Hotkeys::new`] must run on the UI thread (Windows delivers hotkey messages through its
//! event loop); keep the value alive as long as the shortcuts should work.

use crate::{DesktopEvent, EventSender};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 5] = [
        HotkeyAction::PlayPause,
        HotkeyAction::Next,
        HotkeyAction::Previous,
        HotkeyAction::VolumeUp,
        HotkeyAction::VolumeDown,
    ];

    pub fn event(self) -> DesktopEvent {
        match self {
            HotkeyAction::PlayPause => DesktopEvent::TogglePlayPause,
            HotkeyAction::Next => DesktopEvent::Next,
            HotkeyAction::Previous => DesktopEvent::Previous,
            HotkeyAction::VolumeUp => DesktopEvent::VolumeUp,
            HotkeyAction::VolumeDown => DesktopEvent::VolumeDown,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Parsing (platform independent)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HotkeyParseError {
    #[error("empty shortcut")]
    Empty,
    #[error("empty part in shortcut \"{0}\"")]
    EmptyPart(String),
    #[error("shortcut \"{0}\" has no key")]
    NoKey(String),
    #[error("shortcut \"{0}\" has more than one key")]
    MultipleKeys(String),
    #[error("unknown key \"{0}\"")]
    UnknownKey(String),
    #[error(
        "\"{0}\" needs at least one modifier (Ctrl, Alt, Shift or Win), or it would break typing"
    )]
    NeedsModifier(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows key.
    pub meta: bool,
}

impl Modifiers {
    pub fn is_empty(self) -> bool {
        !(self.ctrl || self.alt || self.shift || self.meta)
    }
}

/// A shortcut: modifiers plus one key. The key is stored as its canonical W3C code name
/// (`"Space"`, `"ArrowRight"`, `"KeyP"`, `"Digit1"`, `"F9"`, `"MediaPlayPause"`…).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub modifiers: Modifiers,
    pub key: String,
}

impl Hotkey {
    pub fn new(ctrl: bool, alt: bool, shift: bool, meta: bool, key: &str) -> Self {
        Self {
            modifiers: Modifiers {
                ctrl,
                alt,
                shift,
                meta,
            },
            key: key.to_string(),
        }
    }

    /// `Ctrl+Alt+<key>`, the family of default bindings.
    fn ctrl_alt(key: &str) -> Self {
        Self::new(true, true, false, false, key)
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.modifiers;
        if m.ctrl {
            f.write_str("Ctrl+")?;
        }
        if m.alt {
            f.write_str("Alt+")?;
        }
        if m.shift {
            f.write_str("Shift+")?;
        }
        if m.meta {
            f.write_str("Win+")?;
        }
        f.write_str(&self.key)
    }
}

/// Keys that may be bound without any modifier.
fn standalone_ok(key: &str) -> bool {
    key.starts_with("Media") || key.starts_with("AudioVolume") || is_function_key(key)
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
}

/// Friendly or canonical key name → canonical code name.
fn canonical_key(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    let mut chars = lower.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return Some(format!("Key{}", c.to_ascii_uppercase()));
        }
        if c.is_ascii_digit() {
            return Some(format!("Digit{c}"));
        }
    }
    if let Some(rest) = lower.strip_prefix("key") {
        if rest.len() == 1 && rest.as_bytes()[0].is_ascii_alphabetic() {
            return Some(format!("Key{}", rest.to_ascii_uppercase()));
        }
    }
    if let Some(rest) = lower.strip_prefix("digit") {
        if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() {
            return Some(format!("Digit{rest}"));
        }
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        if (1..=24).contains(&n) {
            return Some(format!("F{n}"));
        }
    }
    let name = match lower.as_str() {
        "space" | "spacebar" => "Space",
        "left" | "arrowleft" => "ArrowLeft",
        "right" | "arrowright" => "ArrowRight",
        "up" | "arrowup" => "ArrowUp",
        "down" | "arrowdown" => "ArrowDown",
        "enter" | "return" => "Enter",
        "esc" | "escape" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "insert" | "ins" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "PageUp",
        "pagedown" | "pgdn" => "PageDown",
        "minus" | "-" => "Minus",
        "equal" | "=" => "Equal",
        "comma" | "," => "Comma",
        "period" | "." => "Period",
        "slash" | "/" => "Slash",
        "semicolon" | ";" => "Semicolon",
        "quote" | "'" => "Quote",
        "backquote" | "`" => "Backquote",
        "backslash" | "\\" => "Backslash",
        "bracketleft" | "[" => "BracketLeft",
        "bracketright" | "]" => "BracketRight",
        "playpause" | "mediaplaypause" => "MediaPlayPause",
        "mediaplay" => "MediaPlay",
        "mediapause" => "MediaPause",
        "mediastop" | "stop" => "MediaStop",
        "nexttrack" | "medianexttrack" | "mediatracknext" => "MediaTrackNext",
        "prevtrack" | "previoustrack" | "mediaprevioustrack" | "mediatrackprevious"
        | "mediatrackprev" => "MediaTrackPrevious",
        "volumeup" | "audiovolumeup" => "AudioVolumeUp",
        "volumedown" | "audiovolumedown" => "AudioVolumeDown",
        "volumemute" | "audiovolumemute" => "AudioVolumeMute",
        _ => return None,
    };
    Some(name.to_string())
}

impl FromStr for Hotkey {
    type Err = HotkeyParseError;

    /// `"Ctrl+Alt+Right"`, `"ctrl + shift + p"`, `"Win+F9"`, `"MediaPlayPause"`…
    /// Case-insensitive; modifiers `Ctrl|Control`, `Alt|Option`, `Shift`, `Win|Super|Meta|Cmd`
    /// (`CmdOrCtrl` = Ctrl); exactly one key.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.trim().is_empty() {
            return Err(HotkeyParseError::Empty);
        }
        let mut modifiers = Modifiers::default();
        let mut key: Option<String> = None;
        for part in s.split('+') {
            let part = part.trim();
            if part.is_empty() {
                return Err(HotkeyParseError::EmptyPart(s.to_string()));
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmdorctrl" | "commandorcontrol" => modifiers.ctrl = true,
                "alt" | "option" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                "win" | "windows" | "super" | "meta" | "cmd" | "command" => modifiers.meta = true,
                _ => {
                    let code = canonical_key(part)
                        .ok_or_else(|| HotkeyParseError::UnknownKey(part.to_string()))?;
                    if key.replace(code).is_some() {
                        return Err(HotkeyParseError::MultipleKeys(s.to_string()));
                    }
                }
            }
        }
        let key = key.ok_or_else(|| HotkeyParseError::NoKey(s.to_string()))?;
        if modifiers.is_empty() && !standalone_ok(&key) {
            return Err(HotkeyParseError::NeedsModifier(key));
        }
        Ok(Hotkey { modifiers, key })
    }
}

/// The shortcut of every action. Stored in the app's settings as strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bindings {
    pub play_pause: Hotkey,
    pub next: Hotkey,
    pub previous: Hotkey,
    pub volume_up: Hotkey,
    pub volume_down: Hotkey,
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            play_pause: Hotkey::ctrl_alt("Space"),
            next: Hotkey::ctrl_alt("ArrowRight"),
            previous: Hotkey::ctrl_alt("ArrowLeft"),
            volume_up: Hotkey::ctrl_alt("ArrowUp"),
            volume_down: Hotkey::ctrl_alt("ArrowDown"),
        }
    }
}

impl Bindings {
    pub fn get(&self, action: HotkeyAction) -> &Hotkey {
        match action {
            HotkeyAction::PlayPause => &self.play_pause,
            HotkeyAction::Next => &self.next,
            HotkeyAction::Previous => &self.previous,
            HotkeyAction::VolumeUp => &self.volume_up,
            HotkeyAction::VolumeDown => &self.volume_down,
        }
    }

    pub fn set(&mut self, action: HotkeyAction, hotkey: Hotkey) {
        match action {
            HotkeyAction::PlayPause => self.play_pause = hotkey,
            HotkeyAction::Next => self.next = hotkey,
            HotkeyAction::Previous => self.previous = hotkey,
            HotkeyAction::VolumeUp => self.volume_up = hotkey,
            HotkeyAction::VolumeDown => self.volume_down = hotkey,
        }
    }

    /// Actions bound to the same shortcut as another one (only the first can work).
    pub fn conflicts(&self) -> Vec<(HotkeyAction, HotkeyAction)> {
        let mut out = Vec::new();
        for (i, a) in HotkeyAction::ALL.iter().enumerate() {
            for b in &HotkeyAction::ALL[i + 1..] {
                if self.get(*a) == self.get(*b) {
                    out.push((*a, *b));
                }
            }
        }
        out
    }
}

/// A shortcut that could not be registered (taken by another application, or invalid).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterFailure {
    pub action: HotkeyAction,
    pub hotkey: Hotkey,
    pub reason: String,
}

// ---------------------------------------------------------------------------------------------
// OS registration
// ---------------------------------------------------------------------------------------------

/// Why no global shortcut can work in this session, if so; the same for as long as it lasts.
/// `None` does not promise that every shortcut is free, see [`RegisterFailure`].
pub fn unavailable() -> Option<&'static str> {
    #[cfg(windows)]
    return None;
    #[cfg(target_os = "linux")]
    return session_without_shortcuts(|name| std::env::var(name).unwrap_or_default());
    #[cfg(not(any(windows, target_os = "linux")))]
    return Some("global shortcuts are not supported on this system");
}

/// The GlobalShortcuts portal is not used on Wayland: it answers after the user went through a
/// dialog, some compositors ignore the keys asked for, and others do not have it at all.
#[cfg(target_os = "linux")]
fn session_without_shortcuts(env: impl Fn(&str) -> String) -> Option<&'static str> {
    if !env("WAYLAND_DISPLAY").is_empty() || env("XDG_SESSION_TYPE") == "wayland" {
        // XWayland would accept them, and only see the keys typed in X11 windows.
        Some("Wayland keeps the keyboard to the focused window")
    } else if env("DISPLAY").is_empty() {
        Some("there is no X server")
    } else {
        None
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub use os::Hotkeys;

#[cfg(not(any(windows, target_os = "linux")))]
pub use fallback::Hotkeys;

#[cfg(any(windows, target_os = "linux"))]
mod os {
    use super::*;
    use global_hotkey::hotkey::{Code, HotKey, Modifiers as GhModifiers};
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use std::collections::HashMap;
    use std::sync::{Mutex, Once};

    /// Where the process-wide global-hotkey handler (installable once) sends events.
    struct Route {
        actions: HashMap<u32, HotkeyAction>,
        events: EventSender,
    }

    static ROUTE: Mutex<Option<Route>> = Mutex::new(None);
    static INSTALL_HANDLER: Once = Once::new();

    fn install_handler() {
        INSTALL_HANDLER.call_once(|| {
            GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
                if event.state() != HotKeyState::Pressed {
                    return;
                }
                if let Ok(route) = ROUTE.lock() {
                    if let Some(route) = route.as_ref() {
                        if let Some(action) = route.actions.get(&event.id()) {
                            let _ = route.events.send(action.event());
                        }
                    }
                }
            }));
        });
    }

    pub(super) fn to_os(hotkey: &Hotkey) -> Result<HotKey, String> {
        let m = hotkey.modifiers;
        let mut mods = GhModifiers::empty();
        if m.ctrl {
            mods |= GhModifiers::CONTROL;
        }
        if m.alt {
            mods |= GhModifiers::ALT;
        }
        if m.shift {
            mods |= GhModifiers::SHIFT;
        }
        if m.meta {
            mods |= GhModifiers::META;
        }
        // Canonical names are the W3C code names global-hotkey parses.
        let code: Code = hotkey
            .key
            .parse::<HotKey>()
            .map(|h| h.key)
            .map_err(|e| e.to_string())?;
        Ok(HotKey::new((!mods.is_empty()).then_some(mods), code))
    }

    pub struct Hotkeys {
        /// On Linux only while the shortcuts are on: its thread polls the X server.
        manager: Option<GlobalHotKeyManager>,
        bindings: Bindings,
        enabled: bool,
        registered: Vec<HotKey>,
        events: EventSender,
    }

    impl Hotkeys {
        /// Create the service (UI thread) and, when `enabled`, register the shortcuts.
        /// Returns the failures too: the app can tell the user which shortcuts are taken.
        pub fn new(
            bindings: Bindings,
            enabled: bool,
            events: EventSender,
        ) -> Result<(Self, Vec<RegisterFailure>), String> {
            install_handler();
            let manager = if cfg!(windows) {
                Some(GlobalHotKeyManager::new().map_err(|e| e.to_string())?)
            } else {
                None
            };
            let mut this = Self {
                manager,
                bindings,
                enabled,
                registered: Vec::new(),
                events,
            };
            let failures = this.apply();
            Ok((this, failures))
        }

        pub fn enabled(&self) -> bool {
            self.enabled
        }

        pub fn bindings(&self) -> &Bindings {
            &self.bindings
        }

        /// Turn the shortcuts on or off, live.
        pub fn set_enabled(&mut self, enabled: bool) -> Vec<RegisterFailure> {
            self.enabled = enabled;
            self.apply()
        }

        /// Replace the bindings, live.
        pub fn set_bindings(&mut self, bindings: Bindings) -> Vec<RegisterFailure> {
            self.bindings = bindings;
            self.apply()
        }

        /// Unregister everything, then register the current bindings if enabled.
        fn apply(&mut self) -> Vec<RegisterFailure> {
            if !self.registered.is_empty() {
                if let Some(manager) = &self.manager {
                    let _ = manager.unregister_all(&self.registered);
                }
                self.registered.clear();
            }
            #[cfg(target_os = "linux")]
            if let Some(reason) = self.connect() {
                return self.all_failed(&reason);
            }
            let mut actions = HashMap::new();
            let mut failures = Vec::new();
            if self.enabled {
                for action in HotkeyAction::ALL {
                    let hotkey = self.bindings.get(action).clone();
                    let result = to_os(&hotkey).and_then(|os| {
                        let manager = self.manager.as_ref().ok_or("not started")?;
                        manager.register(os).map_err(|e| e.to_string())?;
                        Ok(os)
                    });
                    match result {
                        Ok(os) => {
                            actions.insert(os.id(), action);
                            self.registered.push(os);
                        }
                        Err(reason) => failures.push(RegisterFailure {
                            action,
                            hotkey,
                            reason,
                        }),
                    }
                }
            }
            #[cfg(target_os = "linux")]
            if !self.registered.is_empty() && !self.answers() {
                self.manager = None;
                self.registered.clear();
                return self.all_failed("the X server does not answer");
            }
            if let Ok(mut route) = ROUTE.lock() {
                *route = Some(Route {
                    actions,
                    events: self.events.clone(),
                });
            }
            failures
        }

        /// Starts the manager when the shortcuts are on, ends it when they are off. Returns why
        /// it cannot work.
        #[cfg(target_os = "linux")]
        fn connect(&mut self) -> Option<String> {
            if !self.enabled {
                self.manager = None;
                return None;
            }
            if let Some(reason) = unavailable() {
                return Some(reason.into());
            }
            if self.manager.is_none() {
                match GlobalHotKeyManager::new() {
                    Ok(manager) => self.manager = Some(manager),
                    Err(e) => return Some(e.to_string()),
                }
            }
            None
        }

        /// global-hotkey answers "registered" to everything once its thread ended, as it does
        /// when it cannot talk to the X server. A living one refuses the same shortcut twice.
        #[cfg(target_os = "linux")]
        fn answers(&self) -> bool {
            match (&self.manager, self.registered.first()) {
                (Some(manager), Some(first)) => manager.register(*first).is_err(),
                _ => false,
            }
        }

        #[cfg(target_os = "linux")]
        fn all_failed(&self, reason: &str) -> Vec<RegisterFailure> {
            let failed = |action| RegisterFailure {
                action,
                hotkey: self.bindings.get(action).clone(),
                reason: reason.into(),
            };
            HotkeyAction::ALL.into_iter().map(failed).collect()
        }
    }

    impl Drop for Hotkeys {
        fn drop(&mut self) {
            if let Some(manager) = &self.manager {
                let _ = manager.unregister_all(&self.registered);
            }
            if let Ok(mut route) = ROUTE.lock() {
                *route = None;
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod fallback {
    use super::*;

    /// No-op on platforms without global hotkey support in this crate.
    pub struct Hotkeys {
        bindings: Bindings,
        enabled: bool,
    }

    impl Hotkeys {
        pub fn new(
            bindings: Bindings,
            enabled: bool,
            _events: EventSender,
        ) -> Result<(Self, Vec<RegisterFailure>), String> {
            Ok((Self { bindings, enabled }, Vec::new()))
        }

        pub fn enabled(&self) -> bool {
            self.enabled
        }

        pub fn bindings(&self) -> &Bindings {
            &self.bindings
        }

        pub fn set_enabled(&mut self, enabled: bool) -> Vec<RegisterFailure> {
            self.enabled = enabled;
            Vec::new()
        }

        pub fn set_bindings(&mut self, bindings: Bindings) -> Vec<RegisterFailure> {
            self.bindings = bindings;
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<Hotkey, HotkeyParseError> {
        s.parse()
    }

    #[test]
    fn parses_friendly_and_canonical_names() {
        assert_eq!(
            parse("Ctrl+Alt+Right").unwrap(),
            Hotkey::new(true, true, false, false, "ArrowRight")
        );
        assert_eq!(parse("ctrl + alt + ArrowRight"), parse("Ctrl+Alt+Right"));
        assert_eq!(
            parse("Ctrl+Shift+p").unwrap(),
            Hotkey::new(true, false, true, false, "KeyP")
        );
        assert_eq!(
            parse("Win+1").unwrap(),
            Hotkey::new(false, false, false, true, "Digit1")
        );
        assert_eq!(parse("Alt+F9").unwrap().key, "F9");
        assert!(parse("CmdOrCtrl+Space").unwrap().modifiers.ctrl);
    }

    #[test]
    fn media_and_function_keys_need_no_modifier() {
        assert_eq!(parse("MediaPlayPause").unwrap().key, "MediaPlayPause");
        assert_eq!(parse("F8").unwrap().key, "F8");
    }

    #[test]
    fn rejects_bad_shortcuts() {
        assert_eq!(parse(""), Err(HotkeyParseError::Empty));
        assert_eq!(parse("  "), Err(HotkeyParseError::Empty));
        assert!(matches!(
            parse("Ctrl+"),
            Err(HotkeyParseError::EmptyPart(_))
        ));
        assert!(matches!(parse("Ctrl+Alt"), Err(HotkeyParseError::NoKey(_))));
        assert!(matches!(
            parse("Ctrl+A+B"),
            Err(HotkeyParseError::MultipleKeys(_))
        ));
        assert!(matches!(
            parse("Ctrl+Banana"),
            Err(HotkeyParseError::UnknownKey(k)) if k == "Banana"
        ));
        // A bare letter or space would hijack typing everywhere.
        assert!(matches!(
            parse("Space"),
            Err(HotkeyParseError::NeedsModifier(_))
        ));
        assert!(matches!(
            parse("P"),
            Err(HotkeyParseError::NeedsModifier(_))
        ));
    }

    #[test]
    fn display_round_trips() {
        for text in [
            "Ctrl+Alt+Space",
            "Ctrl+Shift+KeyP",
            "Alt+Win+F9",
            "MediaTrackNext",
        ] {
            let h = parse(text).unwrap();
            assert_eq!(h.to_string(), text);
            assert_eq!(parse(&h.to_string()).unwrap(), h);
        }
    }

    #[test]
    fn default_bindings_match_the_spec_and_do_not_conflict() {
        let b = Bindings::default();
        assert_eq!(b.play_pause.to_string(), "Ctrl+Alt+Space");
        assert_eq!(b.next.to_string(), "Ctrl+Alt+ArrowRight");
        assert_eq!(b.previous.to_string(), "Ctrl+Alt+ArrowLeft");
        assert_eq!(b.volume_up.to_string(), "Ctrl+Alt+ArrowUp");
        assert_eq!(b.volume_down.to_string(), "Ctrl+Alt+ArrowDown");
        assert!(b.conflicts().is_empty());
    }

    #[test]
    fn detects_conflicting_bindings() {
        let mut b = Bindings::default();
        b.set(HotkeyAction::Next, b.play_pause.clone());
        assert_eq!(
            b.conflicts(),
            vec![(HotkeyAction::PlayPause, HotkeyAction::Next)]
        );
    }

    #[test]
    fn actions_map_to_events() {
        assert_eq!(
            HotkeyAction::PlayPause.event(),
            DesktopEvent::TogglePlayPause
        );
        assert_eq!(HotkeyAction::VolumeDown.event(), DesktopEvent::VolumeDown);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn shortcuts_need_an_x11_session() {
        let session = |vars: &'static [(&str, &str)]| {
            session_without_shortcuts(|name| {
                let var = vars.iter().find(|(n, _)| *n == name);
                var.map(|(_, value)| value.to_string()).unwrap_or_default()
            })
        };
        assert_eq!(
            session(&[("DISPLAY", ":0"), ("XDG_SESSION_TYPE", "x11")]),
            None
        );
        assert_eq!(session(&[("DISPLAY", ":0")]), None);
        // XWayland gives a DISPLAY too.
        assert!(session(&[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-0")]).is_some());
        assert!(session(&[("DISPLAY", ":0"), ("XDG_SESSION_TYPE", "wayland")]).is_some());
        assert!(session(&[]).is_some());
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn every_default_binding_converts_for_the_os() {
        let b = Bindings::default();
        for action in HotkeyAction::ALL {
            os::to_os(b.get(action)).unwrap_or_else(|e| panic!("{action:?}: {e}"));
        }
        // Distinct shortcuts give distinct OS ids.
        let ids: std::collections::HashSet<u32> = HotkeyAction::ALL
            .iter()
            .map(|a| os::to_os(b.get(*a)).unwrap().id())
            .collect();
        assert_eq!(ids.len(), 5);
    }
}
