//! User settings, persisted as JSON in [`crate::paths::settings_file`].
//! Every field has a default, so older files keep loading (`#[serde(default)]`).
use crate::model::AudioQuality;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub audio: Audio,
    pub discord: Discord,
    pub downloads: Downloads,
    pub updates: Updates,
    pub system: System,
    pub language: Language,
    /// The last order chosen for each kind of list.
    pub sorting: Sorting,
    pub privacy: Privacy,
    pub remote: Remote,
    /// The page shown when DeezRust last closed, as a route path, for [`StartPage::Last`]. State
    /// rather than a setting: exports leave it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_page: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    System,
    French,
    English,
}

/// What a list is ordered by. Each list offers some of these: a playlist's tracks by date added,
/// title, artist…, the library's albums by name, artist or release date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum SortKey {
    /// As Deezer gives it: the playlist's order, the most recent first in the library.
    #[default]
    Default,
    /// When a track was added to the playlist (or loved).
    Added,
    /// The title of a track, or the name of an album, playlist, artist or podcast.
    Title,
    Artist,
    Album,
    Duration,
    /// The release date of an album.
    Release,
    /// The number of tracks of a playlist.
    Tracks,
}

impl SortKey {
    /// Dates and counts start with the newest or the largest, the rest from A to Z.
    pub fn descends_first(self) -> bool {
        matches!(self, SortKey::Added | SortKey::Release | SortKey::Tracks)
    }
}

/// How a list is ordered: by what, and which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SortOrder {
    pub key: SortKey,
    pub descending: bool,
}

impl SortOrder {
    /// `key`, the way it reads best.
    pub fn by(key: SortKey) -> Self {
        Self {
            key,
            descending: key.descends_first(),
        }
    }

    /// What choosing `key` gives: the same key again turns the order around, another one starts
    /// its natural way.
    pub fn choose(self, key: SortKey) -> Self {
        if key == self.key {
            self.flipped()
        } else {
            Self::by(key)
        }
    }

    pub fn flipped(self) -> Self {
        Self {
            descending: !self.descending,
            ..self
        }
    }
}

/// The last order chosen for each kind of list, the same for every playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Sorting {
    /// The tracks of a playlist.
    pub tracks: SortOrder,
    /// The favourite tracks.
    pub favourites: SortOrder,
    pub playlists: SortOrder,
    pub albums: SortOrder,
    pub artists: SortOrder,
    pub podcasts: SortOrder,
}

/// The colours of the whole UI. The accent comes on top of any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePreset {
    /// "Sombre", the original look.
    #[default]
    Dark,
    /// Pure black backgrounds, for OLED screens.
    Oled,
    Light,
    /// A warm dark, tinted with the logo's colour.
    Rouille,
    /// Deep navy.
    Midnight,
    /// Light or dark as Windows is, following it when it switches.
    System,
}

impl ThemePreset {
    pub const ALL: [ThemePreset; 6] = [
        ThemePreset::Dark,
        ThemePreset::Oled,
        ThemePreset::Light,
        ThemePreset::Rouille,
        ThemePreset::Midnight,
        ThemePreset::System,
    ];
}

/// The material of the main window's title bar (Windows 11 22H2 and later).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WindowBackdrop {
    /// The title bar takes the colours of the theme.
    #[default]
    None,
    Mica,
    Acrylic,
}

impl WindowBackdrop {
    pub const ALL: [WindowBackdrop; 3] = [
        WindowBackdrop::None,
        WindowBackdrop::Mica,
        WindowBackdrop::Acrylic,
    ];
}

/// The flavour of the logo shown by the windows and the tray (the .exe keeps Signature).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AppIcon {
    /// White glyph on the Rouille squircle.
    #[default]
    Signature,
    /// Rouille glyph on an Encre squircle.
    Dark,
    /// Encre glyph on a white squircle.
    Light,
    /// Monochrome, for tinted surfaces.
    Tinted,
}

impl AppIcon {
    pub const ALL: [AppIcon; 4] = [
        AppIcon::Signature,
        AppIcon::Dark,
        AppIcon::Light,
        AppIcon::Tinted,
    ];
}

/// Where DeezRust opens. Without network it opens on the downloaded music whatever this says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StartPage {
    #[default]
    Home,
    /// The home page, with Flow playing.
    Flow,
    /// The favourite tracks, first page of the library.
    Library,
    Search,
    Downloaded,
    /// Where DeezRust was when it closed ([`Settings::last_page`]).
    Last,
}

impl StartPage {
    pub const ALL: [StartPage; 6] = [
        StartPage::Home,
        StartPage::Flow,
        StartPage::Library,
        StartPage::Search,
        StartPage::Downloaded,
        StartPage::Last,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemePreset,
    /// Accent colour as #RRGGBB.
    pub accent: String,
    /// Tint the UI with the current cover's dominant colour.
    pub dynamic_accent: bool,
    /// UI scale factor (1.0 = 100 %).
    pub scale: f32,
    pub compact_lists: bool,
    pub animations: bool,
    pub backdrop: WindowBackdrop,
    pub app_icon: AppIcon,
    pub start_page: StartPage,
}

impl Appearance {
    /// The range of [`Appearance::scale`].
    pub const SCALES: std::ops::RangeInclusive<f32> = 0.75..=2.0;
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemePreset::Dark,
            accent: "#FF4F1F".into(),
            dynamic_accent: true,
            scale: 1.0,
            compact_lists: false,
            animations: true,
            backdrop: WindowBackdrop::None,
            app_icon: AppIcon::Signature,
            start_page: StartPage::Home,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// Output device name; None = system default.
    pub output_device: Option<String>,
    /// 0.0..=1.0
    pub volume: f32,
    pub streaming_quality: AudioQuality,
    /// FLAC by default; downloads fall back to the best quality the account allows.
    pub download_quality: AudioQuality,
    pub normalize: bool,
    pub gapless: bool,
    /// 0 = off.
    pub crossfade_secs: f32,
    pub equalizer: Equalizer,
    /// Exclusive mode (WASAPI) when the backend supports it.
    pub exclusive_mode: bool,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            output_device: None,
            volume: 0.8,
            streaming_quality: AudioQuality::Mp3_320,
            download_quality: AudioQuality::Flac,
            normalize: true,
            gapless: true,
            crossfade_secs: 0.0,
            equalizer: Equalizer::default(),
            exclusive_mode: false,
        }
    }
}

/// 10-band graphic EQ at 31, 62, 125, 250, 500, 1k, 2k, 4k, 8k, 16k Hz.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Equalizer {
    pub enabled: bool,
    pub preset: String,
    /// Gain per band in dB, -12.0..=12.0.
    pub bands_db: [f32; 10],
    pub preamp_db: f32,
}

impl Equalizer {
    pub const FREQUENCIES_HZ: [f32; 10] = [
        31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
    ];
}

impl Default for Equalizer {
    fn default() -> Self {
        Self {
            enabled: false,
            preset: "Flat".into(),
            bands_db: [0.0; 10],
            preamp_db: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Discord {
    pub enabled: bool,
    pub show_when_paused: bool,
    pub show_cover: bool,
    /// Adds a "Listen on Deezer" button.
    pub show_buttons: bool,
}

impl Default for Discord {
    fn default() -> Self {
        Self {
            enabled: true,
            show_when_paused: false,
            show_cover: true,
            show_buttons: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Downloads {
    /// None = [`crate::paths::offline_dir`].
    pub folder: Option<PathBuf>,
    pub concurrent: u8,
    /// Download over metered connections.
    pub on_metered: bool,
    /// Max size of the offline library in MB, 0 = unlimited.
    pub max_size_mb: u64,
}

impl Default for Downloads {
    fn default() -> Self {
        Self {
            folder: None,
            concurrent: 3,
            on_metered: false,
            max_size_mb: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UpdateChannel {
    #[default]
    Stable,
    /// Includes GitHub pre-releases.
    Beta,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    pub auto_check: bool,
    /// Download and install without asking (applied at next start).
    pub auto_install: bool,
    pub channel: UpdateChannel,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            auto_check: true,
            auto_install: true,
            channel: UpdateChannel::Stable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct System {
    pub close_to_tray: bool,
    pub start_with_windows: bool,
    pub start_minimized: bool,
    pub media_keys: bool,
    pub global_hotkeys: bool,
    pub notifications_on_track_change: bool,
}

impl Default for System {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            start_with_windows: false,
            start_minimized: false,
            media_keys: true,
            global_hotkeys: false,
            notifications_on_track_change: false,
        }
    }
}

/// What DeezRust keeps of what the user does, on this computer only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Privacy {
    /// Record the listening statistics (« Mes stats »).
    pub record_stats: bool,
}

impl Default for Privacy {
    fn default() -> Self {
        Self { record_stats: true }
    }
}

/// DeezRust controlled from a phone, over the local network. The paired phones are not settings:
/// the server keeps them in a file of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remote {
    /// Off: no port is open.
    pub enabled: bool,
    pub port: u16,
}

impl Remote {
    /// The same as dz-remote's.
    pub const DEFAULT_PORT: u16 = 47_800;
    /// The ports to choose from: those below are the system's.
    pub const PORTS: std::ops::RangeInclusive<u16> = 1024..=u16::MAX;
}

impl Default for Remote {
    fn default() -> Self {
        Self {
            enabled: false,
            port: Self::DEFAULT_PORT,
        }
    }
}

impl Settings {
    /// Load from disk; a missing or unreadable file yields the defaults.
    pub fn load() -> Self {
        std::fs::read_to_string(crate::paths::settings_file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Save atomically (write a temp file, then rename).
    pub fn save(&self) -> std::io::Result<()> {
        let path = crate::paths::settings_file();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(tmp, path)
    }

    /// The settings as a file to keep or to bring to another computer. The session is not in
    /// the settings (see the session store), so it never travels; neither does the last page.
    pub fn export(&self) -> String {
        let settings = Settings {
            last_page: None,
            ..self.clone()
        };
        let file = ExportFile {
            app: EXPORT_APP.to_owned(),
            format: EXPORT_FORMAT,
            settings,
        };
        // Plain data: serialising it cannot fail.
        serde_json::to_string_pretty(&file).unwrap_or_default()
    }

    /// Reads a file made by [`Settings::export`]. What belongs to this computer stays as it is
    /// in `here`: where the offline library is (it moves only with its files), the output
    /// device, the last page, and whether phones may control it (a file never opens a port).
    pub fn import(json: &str, here: &Settings) -> Result<Settings, ImportError> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| ImportError::NotJson(e.to_string()))?;
        if value.get("app").and_then(|a| a.as_str()) != Some(EXPORT_APP) {
            return Err(ImportError::NotSettings);
        }
        let format = value.get("format").and_then(|f| f.as_u64()).unwrap_or(0);
        if format > u64::from(EXPORT_FORMAT) {
            return Err(ImportError::TooNew);
        }
        let settings = value.get("settings").ok_or(ImportError::NotSettings)?;
        let mut settings: Settings = serde_json::from_value(settings.clone())
            .map_err(|e| ImportError::Invalid(e.to_string()))?;
        settings.check().map_err(ImportError::Invalid)?;
        settings.downloads.folder.clone_from(&here.downloads.folder);
        settings
            .audio
            .output_device
            .clone_from(&here.audio.output_device);
        settings.last_page.clone_from(&here.last_page);
        settings.remote.clone_from(&here.remote);
        Ok(settings)
    }

    /// The first value out of its range, by name.
    fn check(&self) -> Result<(), String> {
        let within = |v: f32, range: std::ops::RangeInclusive<f32>| range.contains(&v);
        let a = &self.appearance;
        let accent = a.accent.strip_prefix('#').unwrap_or_default();
        let audio = &self.audio;
        let eq = &audio.equalizer;
        let checks = [
            (
                "appearance.accent",
                accent.len() == 6 && accent.chars().all(|c| c.is_ascii_hexdigit()),
            ),
            ("appearance.scale", within(a.scale, Appearance::SCALES)),
            ("audio.volume", within(audio.volume, 0.0..=1.0)),
            (
                "audio.crossfade_secs",
                within(audio.crossfade_secs, 0.0..=12.0),
            ),
            (
                "audio.equalizer.bands_db",
                eq.bands_db.iter().all(|db| within(*db, -12.0..=12.0)),
            ),
            (
                "audio.equalizer.preamp_db",
                within(eq.preamp_db, -12.0..=12.0),
            ),
            (
                "downloads.concurrent",
                (1..=8).contains(&self.downloads.concurrent),
            ),
            ("remote.port", Remote::PORTS.contains(&self.remote.port)),
        ];
        match checks.into_iter().find(|(_, ok)| !ok) {
            Some((name, _)) => Err(name.to_owned()),
            None => Ok(()),
        }
    }
}

/// What says that a JSON file holds DeezRust settings.
const EXPORT_APP: &str = "DeezRust";
/// Raised when an export can no longer be read by an older DeezRust.
const EXPORT_FORMAT: u32 = 1;

#[derive(Serialize)]
struct ExportFile {
    app: String,
    format: u32,
    settings: Settings,
}

/// Why a settings file cannot be imported.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("not JSON: {0}")]
    NotJson(String),
    #[error("not DeezRust settings")]
    NotSettings,
    #[error("made by a newer DeezRust")]
    TooNew,
    /// A value of the wrong type or out of its range: says which.
    #[error("invalid value: {0}")]
    Invalid(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_files_keep_loading() {
        let s: Settings = serde_json::from_str(r#"{"audio":{"volume":0.5}}"#).unwrap();
        assert_eq!(s.audio.volume, 0.5);
        assert!(s.audio.gapless);
        // Rouille, the logo's colour.
        assert_eq!(s.appearance.accent, "#FF4F1F");
    }

    #[test]
    fn appearance_from_before_the_presets_keeps_loading() {
        let old = r##"{"appearance":{"theme":"Light","accent":"#14B8A6","dynamic_accent":false,
            "scale":1.25,"compact_lists":true,"animations":false}}"##;
        let s: Settings = serde_json::from_str(old).unwrap();
        let a = &s.appearance;
        assert_eq!(
            (a.theme, a.accent.as_str(), a.scale),
            (ThemePreset::Light, "#14B8A6", 1.25)
        );
        assert_eq!(a.backdrop, WindowBackdrop::None);
        assert_eq!(a.app_icon, AppIcon::Signature);
        assert_eq!(a.start_page, StartPage::Home);
        assert_eq!(s.last_page, None);
    }

    #[test]
    fn new_fields_round_trip() {
        let mut s = Settings::default();
        s.appearance.theme = ThemePreset::Midnight;
        s.appearance.backdrop = WindowBackdrop::Acrylic;
        s.appearance.app_icon = AppIcon::Tinted;
        s.appearance.start_page = StartPage::Last;
        s.last_page = Some("album/302127".into());
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), s);
    }

    #[test]
    fn sorting_round_trips_and_old_files_sort_as_deezer_does() {
        let old: Settings = serde_json::from_str(r#"{"audio":{"volume":0.5}}"#).unwrap();
        assert_eq!(old.sorting, Sorting::default());
        assert_eq!(old.sorting.tracks.key, SortKey::Default);
        let mut s = Settings::default();
        s.sorting.tracks = SortOrder::by(SortKey::Added);
        s.sorting.albums = SortOrder::by(SortKey::Artist).flipped();
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), s);
        // A file from before some list had an order of its own.
        let partial: Settings =
            serde_json::from_str(r#"{"sorting":{"tracks":{"key":"Title"}}}"#).unwrap();
        assert_eq!(partial.sorting.tracks, SortOrder::by(SortKey::Title));
        assert_eq!(partial.sorting.playlists, SortOrder::default());
    }

    #[test]
    fn choosing_the_same_order_again_turns_it_around() {
        let added = SortOrder::default().choose(SortKey::Added);
        assert!(added.descending, "newest first");
        assert!(!added.choose(SortKey::Added).descending);
        let title = added.choose(SortKey::Title);
        assert_eq!(title, SortOrder::by(SortKey::Title));
        assert!(!title.descending);
        assert!(title.choose(SortKey::Title).descending);
    }

    #[test]
    fn export_then_import_gives_the_same_settings() {
        let mut s = Settings::default();
        s.appearance.theme = ThemePreset::Oled;
        s.appearance.accent = "#A238FF".into();
        s.audio.crossfade_secs = 4.5;
        s.language = Language::English;
        let json = s.export();
        assert_eq!(Settings::import(&json, &Settings::default()), Ok(s));
    }

    #[test]
    fn exports_hold_no_session_and_no_local_state() {
        let s = Settings {
            last_page: Some("settings".into()),
            ..Settings::default()
        };
        let json = s.export().to_lowercase();
        for word in ["arl", "session", "token", "last_page"] {
            assert!(!json.contains(word), "{word} in {json}");
        }
    }

    #[test]
    fn import_keeps_what_belongs_to_this_computer() {
        let mut there = Settings::default();
        there.downloads.folder = Some(PathBuf::from("E:/Ailleurs"));
        there.audio.output_device = Some("Casque".into());
        let mut here = Settings::default();
        here.downloads.folder = Some(PathBuf::from("D:/Musique"));
        here.last_page = Some("search".into());
        let imported = Settings::import(&there.export(), &here).unwrap();
        assert_eq!(imported.downloads.folder, here.downloads.folder);
        assert_eq!(imported.audio.output_device, None);
        assert_eq!(imported.last_page, here.last_page);
    }

    #[test]
    fn the_phone_remote_is_off_until_turned_on_here() {
        let old: Settings = serde_json::from_str(r#"{"audio":{"volume":0.5}}"#).unwrap();
        assert!(!old.remote.enabled);
        assert_eq!(old.remote.port, Remote::DEFAULT_PORT);
        let partial: Settings = serde_json::from_str(r#"{"remote":{"enabled":true}}"#).unwrap();
        assert_eq!(partial.remote.port, Remote::DEFAULT_PORT);

        let on = Settings {
            remote: Remote {
                enabled: true,
                port: 50_000,
            },
            ..Settings::default()
        };
        let json = serde_json::to_string(&on).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), on);
        // A file from another computer neither opens nor closes the port of this one.
        let here = Settings::default();
        let imported = Settings::import(&on.export(), &here).unwrap();
        assert_eq!(imported.remote, here.remote);
        assert_eq!(Settings::import(&here.export(), &on).unwrap(), on);
    }

    #[test]
    fn import_rejects_malformed_files() {
        let here = Settings::default();
        let import = |json: &str| Settings::import(json, &here);
        assert!(matches!(import("{ not json"), Err(ImportError::NotJson(_))));
        assert_eq!(import("[1, 2]"), Err(ImportError::NotSettings));
        assert_eq!(
            import(r#"{"audio":{"volume":0.5}}"#),
            Err(ImportError::NotSettings)
        );
        assert_eq!(
            import(r#"{"app":"DeezRust","format":99,"settings":{}}"#),
            Err(ImportError::TooNew)
        );
        assert!(matches!(
            import(r#"{"app":"DeezRust","format":1,"settings":{"audio":{"volume":"loud"}}}"#),
            Err(ImportError::Invalid(_))
        ));
        assert!(matches!(
            import(r#"{"app":"DeezRust","format":1,"settings":{"appearance":{"theme":"Neon"}}}"#),
            Err(ImportError::Invalid(_))
        ));
        assert_eq!(
            import(r#"{"app":"DeezRust","format":1,"settings":{"audio":{"volume":3.0}}}"#),
            Err(ImportError::Invalid("audio.volume".into()))
        );
        assert_eq!(
            import(r##"{"app":"DeezRust","format":1,"settings":{"appearance":{"accent":"#12"}}}"##),
            Err(ImportError::Invalid("appearance.accent".into()))
        );
        // An older export, with fewer fields, is fine.
        assert_eq!(
            import(r#"{"app":"DeezRust","format":1,"settings":{}}"#),
            Ok(Settings::default())
        );
    }
}
