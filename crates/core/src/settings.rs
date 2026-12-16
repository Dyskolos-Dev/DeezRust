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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    System,
    French,
    English,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeMode,
    /// Accent colour as #RRGGBB.
    pub accent: String,
    /// Tint the UI with the current cover's dominant colour.
    pub dynamic_accent: bool,
    /// UI scale factor (1.0 = 100 %).
    pub scale: f32,
    pub compact_lists: bool,
    pub animations: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            accent: "#FF4F1F".into(),
            dynamic_accent: true,
            scale: 1.0,
            compact_lists: false,
            animations: true,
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
}
