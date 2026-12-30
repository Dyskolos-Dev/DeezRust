//! The server. For now a stand-in with the final interface: it listens to nothing.
use crate::api::*;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Listens until it is dropped, which closes every connection.
pub struct Server {
    port: u16,
    devices: Mutex<Vec<Device>>,
    _requests: mpsc::UnboundedSender<Request>,
}

impl Server {
    /// Starts to listen. Must be called in a tokio runtime.
    pub async fn start(
        config: Config,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Request>), StartError> {
        let (requests, receiver) = mpsc::unbounded_channel();
        let server = Self {
            port: config.port,
            devices: Mutex::new(Vec::new()),
            _requests: requests,
        };
        Ok((server, receiver))
    }

    /// What the phones show from now on. Never blocks.
    pub fn publish(&self, _state: State) {}

    /// The addresses to choose from, the most likely one first (not a VPN, Docker or WSL).
    pub fn addresses(&self) -> Vec<Address> {
        vec![Address {
            ip: [192, 168, 1, 20].into(),
            interface: "Wi-Fi".into(),
        }]
    }

    /// A new invitation at `address` (the first one by default); the previous one stops working.
    pub fn invite(&self, address: Option<&Address>) -> Result<Pairing, StartError> {
        let first = self.addresses().into_iter().next();
        let address = address.cloned().or(first).ok_or(StartError::NoNetwork)?;
        Ok(Pairing {
            url: format!("http://{}:{}/#stand-in", address.ip, self.port),
            expires_at: Instant::now() + Duration::from_secs(120),
        })
    }

    /// Takes the invitation back, when its QR code is no longer shown.
    pub fn cancel_invitation(&self) {}

    pub fn devices(&self) -> Vec<Device> {
        self.devices.lock().map(|d| d.clone()).unwrap_or_default()
    }

    /// Forgets a phone, and disconnects it at once.
    pub fn remove(&self, id: &str) {
        if let Ok(mut devices) = self.devices.lock() {
            devices.retain(|d| d.id != id);
        }
    }

    pub fn set_language(&self, _language: Language) {}
}
