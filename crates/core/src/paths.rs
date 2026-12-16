//! On-disk locations, e.g. %APPDATA%\DeezRust\ on Windows.
use std::path::PathBuf;

fn dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("dev", "Dyskolos", "DeezRust")
}

/// Settings, session (encrypted ARL) and small state files.
pub fn config_dir() -> PathBuf {
    dirs()
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".deezrust/config"))
}

/// Disposable caches (images, API responses).
pub fn cache_dir() -> PathBuf {
    dirs()
        .map(|d| d.cache_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".deezrust/cache"))
}

/// Default folder of the offline library (overridable in settings).
pub fn offline_dir() -> PathBuf {
    dirs()
        .map(|d| d.data_local_dir().join("offline"))
        .unwrap_or_else(|| PathBuf::from(".deezrust/offline"))
}

pub fn settings_file() -> PathBuf {
    config_dir().join("settings.json")
}
