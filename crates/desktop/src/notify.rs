//! Optional toast on track change ("Title — Artists, Album").
//!
//! Toasts are shown from a small thread so a slow shell never stalls the app. Each track is
//! announced once (resuming or seeking within it does not repeat the toast). On non-Windows
//! platforms nothing is shown.

use dz_core::Track;
use std::sync::mpsc::{self, Sender};

/// Title and body of the toast for a track.
pub fn toast_text(track: &Track) -> (String, String) {
    let title = match track.version.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(version) => format!("{} ({})", track.title, version.trim()),
        None => track.title.clone(),
    };
    let mut parts = Vec::new();
    let artists = track.artist_names();
    if !artists.is_empty() {
        parts.push(artists);
    }
    if !track.album.title.is_empty() {
        parts.push(track.album.title.clone());
    }
    (title, parts.join(" — "))
}

enum Command {
    SetEnabled(bool),
    Track(Box<Track>),
    Shutdown,
}

pub struct Notifier {
    tx: Sender<Command>,
}

impl Notifier {
    /// `app_id`: the Windows AppUserModelID the toast is attributed to. `None` uses the
    /// shell's default, which always displays; set the id the installer registers
    /// (shortcut with the same AUMID) to get the DeezRust name and icon on toasts.
    pub fn spawn(enabled: bool, app_id: Option<String>) -> Self {
        let (tx, rx) = mpsc::channel::<Command>();
        let spawned = std::thread::Builder::new()
            .name("dz-notify".into())
            .spawn(move || {
                let mut enabled = enabled;
                let mut last_id = None;
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        Command::SetEnabled(on) => enabled = on,
                        Command::Track(track) => {
                            if enabled && last_id != Some(track.id) {
                                show(&track, app_id.as_deref());
                            }
                            // Remember it even when disabled: enabling mid-track must not toast it.
                            last_id = Some(track.id);
                        }
                        Command::Shutdown => break,
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("could not start the notification thread: {e}");
        }
        Self { tx }
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(Command::SetEnabled(enabled));
    }

    /// Call whenever the current track changes (and on `playing` updates, it is deduplicated).
    pub fn track_changed(&self, track: &Track) {
        let _ = self.tx.send(Command::Track(Box::new(track.clone())));
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
    }
}

#[cfg(windows)]
fn show(track: &Track, app_id: Option<&str>) {
    let (title, body) = toast_text(track);
    let mut toast = notify_rust::Notification::new();
    toast.summary(&title).body(&body);
    if let Some(logo) = logo_file() {
        toast.image_path(&logo.to_string_lossy());
    }
    if let Some(id) = app_id {
        toast.app_id(id);
    }
    if let Err(e) = toast.show() {
        tracing::debug!("toast failed: {e}");
    }
}

/// The logo as a file (toasts only take a path), written to the cache folder once.
#[cfg(windows)]
fn logo_file() -> Option<std::path::PathBuf> {
    static LOGO: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| {
        let dir = dz_core::paths::cache_dir().join("brand");
        let file = dir.join("icon-256.png");
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&file, LOGO_PNG).ok()?;
        Some(file)
    })
    .clone()
}

#[cfg(windows)]
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/brand/generated/icon-256.png");

#[cfg(not(windows))]
fn show(_track: &Track, _app_id: Option<&str>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use dz_core::{AlbumRef, ArtistRef};

    fn track() -> Track {
        Track {
            id: 1,
            title: "Get Lucky".into(),
            artists: vec![ArtistRef {
                name: "Daft Punk".into(),
                ..Default::default()
            }],
            album: AlbumRef {
                title: "Random Access Memories".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn toast_has_title_and_artist_album_body() {
        let (title, body) = toast_text(&track());
        assert_eq!(title, "Get Lucky");
        assert_eq!(body, "Daft Punk — Random Access Memories");
    }

    #[test]
    fn toast_handles_missing_fields_and_versions() {
        let mut t = track();
        t.version = Some("Radio Edit".into());
        t.artists.clear();
        t.album.title.clear();
        let (title, body) = toast_text(&t);
        assert_eq!(title, "Get Lucky (Radio Edit)");
        assert_eq!(body, "");
    }
}
