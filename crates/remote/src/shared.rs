//! What the server and its connections have in common.
use crate::api::{Language, Request, State};
use crate::devices::Devices;
use crate::joining::Joining;
use crate::limits::Limits;
use crate::party::Parties;
use crate::wire::Shown;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio::sync::{mpsc, watch};

pub struct Shared {
    pub computer: String,
    pub shown: watch::Sender<Shown>,
    pub devices: Devices,
    pub joining: Joining,
    /// In memory only: it ends with the server.
    pub parties: Parties,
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
            party: None,
        };
        Self {
            computer,
            shown: watch::Sender::new(shown),
            devices,
            joining: Joining::default(),
            parties: Parties::default(),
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

    /// Tells the phones, the guests and the app how the party is now.
    pub fn tell_party(&self) {
        self.shown.send_if_modified(|shown| {
            // Read in here: two changes at once are told in their order.
            let party = self.parties.party();
            if shown.party == party {
                return false;
            }
            shown.party.clone_from(&party);
            self.ask(Request::Party(party))
        });
    }

    /// Starts a party; the one that goes on, if any, stays. False when there is none.
    pub fn start_party(&self) -> bool {
        let started = match self.parties.start(Instant::now()) {
            Ok(started) => started,
            Err(error) => {
                tracing::warn!(%error, "no party can start");
                return false;
            }
        };
        if started {
            tracing::info!("a party started");
            self.tell_party();
        }
        true
    }

    /// Ends the party: its guests are out at once.
    pub fn end_party(&self) {
        if self.parties.end() {
            tracing::info!("the party ended");
            self.tell_party();
        }
    }

    pub fn send_away(&self, guest: &str) -> bool {
        let gone = self.parties.send_away(guest);
        if gone {
            self.tell_party();
        }
        gone
    }
}
