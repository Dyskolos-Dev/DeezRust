//! Toasts through the notification service
//! (<https://specifications.freedesktop.org/notification-spec/latest/>).

use super::{logo_file, toast_text};
use crate::{dbus, DESKTOP_ID};
use dz_core::Track;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// Past it, a slow cover is not worth a late toast: the logo stands in.
const COVER_TIMEOUT: Duration = Duration::from_secs(3);

/// Shows the toasts, on the thread of [`super::Notifier`].
pub struct Toaster {
    /// The session bus, from the first toast on.
    service: Option<Service>,
    http: Option<reqwest::blocking::Client>,
}

struct Service {
    connection: Connection,
    /// The body is read as HTML.
    markup: bool,
    /// The toast on screen, which the next one replaces; 0 for none.
    last: u32,
}

impl Toaster {
    pub fn new(_app_id: Option<String>) -> Self {
        Self {
            service: None,
            http: None,
        }
    }

    pub fn show(&mut self, track: &Track) {
        // Nobody to show it to: no cover to fetch either.
        let mut service = match self.service.take().map_or_else(Service::connect, Ok) {
            Ok(service) => service,
            Err(e) => return tracing::debug!("no notification service: {e}"),
        };
        let image = self.cover_file(track).or_else(logo_file);
        match service.notify(track, image) {
            Ok(()) => self.service = Some(service),
            // Connects again for the next one.
            Err(e) => tracing::debug!("toast failed: {e}"),
        }
    }

    /// The cover as a file: the service takes no URL. Only the last one is kept, under a name of
    /// its own as some services remember a picture by its path.
    fn cover_file(&mut self, track: &Track) -> Option<PathBuf> {
        let cover = &track.album.cover;
        let url = cover.url(250)?;
        let name: String = cover
            .md5
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let dir = dz_core::paths::cache_dir().join("notify");
        let file = dir.join(format!("{name}.jpg"));
        if file.exists() {
            return Some(file);
        }
        let bytes = self
            .download(&url)
            .map_err(|e| tracing::debug!("no cover for the toast: {e}"))
            .ok()?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&file, bytes).ok()?;
        Some(file)
    }

    fn download(&mut self, url: &str) -> reqwest::Result<Vec<u8>> {
        let http = match self.http.take() {
            Some(http) => http,
            None => reqwest::blocking::Client::builder()
                .timeout(COVER_TIMEOUT)
                .build()?,
        };
        let response = self.http.insert(http).get(url).send()?;
        Ok(response.error_for_status()?.bytes()?.to_vec())
    }
}

impl Service {
    fn connect() -> zbus::Result<Self> {
        let connection = dbus::session()?;
        let reply =
            connection.call_method(Some(SERVICE), PATH, Some(SERVICE), "GetCapabilities", &())?;
        let capabilities: Vec<String> = reply.body().deserialize()?;
        Ok(Self {
            connection,
            markup: capabilities.iter().any(|c| c == "body-markup"),
            last: 0,
        })
    }

    fn notify(&mut self, track: &Track, image: Option<PathBuf>) -> zbus::Result<()> {
        let (title, mut body) = toast_text(track);
        if self.markup {
            body = dbus::escape_markup(&body);
        }
        let mut hints: HashMap<&str, Value> = HashMap::from([
            ("desktop-entry", DESKTOP_ID.into()),
            // Old tracks do not fill the notification list.
            ("transient", true.into()),
        ]);
        if let Some(image) = image {
            hints.insert("image-path", image.to_string_lossy().into_owned().into());
        }
        let no_actions: Vec<&str> = Vec::new();
        let toast = (
            "DeezRust", self.last, DESKTOP_ID, title, body, no_actions, hints, -1i32,
        );
        let reply =
            self.connection
                .call_method(Some(SERVICE), PATH, Some(SERVICE), "Notify", &toast)?;
        self.last = reply.body().deserialize()?;
        Ok(())
    }
}
