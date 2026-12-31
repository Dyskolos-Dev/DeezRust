//! What the server and its connections have in common.
use crate::api::{Language, Request, State};
use crate::devices::Devices;
use crate::joining::Joining;
use crate::limits::Limits;
use crate::wire::Shown;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio::sync::{mpsc, watch};

pub struct Shared {
    pub computer: String,
    pub shown: watch::Sender<Shown>,
    pub devices: Devices,
    pub joining: Joining,
    pub limits: Arc<Limits>,
    /// Our name on the network and the port, as in an address: set once we answer for it.
    host: OnceLock<String>,
    requests: mpsc::UnboundedSender<Request>,
}

impl Shared {
    pub fn new(
        computer: String,
        language: Language,
        devices: Devices,
        requests: mpsc::UnboundedSender<Request>,
    ) -> Self {
        let shown = Shown {
            state: State::default(),
            at: Instant::now(),
            language,
        };
        Self {
            computer,
            shown: watch::Sender::new(shown),
            devices,
            joining: Joining::default(),
            limits: Arc::default(),
            host: OnceLock::new(),
            requests,
        }
    }

    /// The name the web app can also be opened at, if any. The only one: any other would be one
    /// that someone else's DNS points at us (DNS rebinding).
    pub fn host(&self) -> Option<&str> {
        self.host.get().map(String::as_str)
    }

    pub fn answers_for(&self, host: String) {
        let _ = self.host.set(host);
    }

    pub fn language(&self) -> Language {
        self.shown.borrow().language
    }

    /// Asks the app. False when it no longer listens.
    pub fn ask(&self, request: Request) -> bool {
        self.requests.send(request).is_ok()
    }

    pub fn tell_devices(&self) {
        self.ask(Request::Devices(self.devices.list()));
    }
}
