//! What the server and its connections have in common.
use crate::api::{Language, Request, State};
use crate::devices::Devices;
use crate::limits::Limits;
use crate::wire::Shown;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{mpsc, watch};

pub struct Shared {
    pub computer: String,
    pub shown: watch::Sender<Shown>,
    pub devices: Devices,
    pub limits: Arc<Limits>,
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
            limits: Arc::default(),
            requests,
        }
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
