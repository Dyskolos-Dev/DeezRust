//! The server: it listens, and hands each connection to [`crate::http`].
use crate::api::*;
use crate::devices::Devices;
use crate::shared::Shared;
use crate::{http, net};
use std::future::poll_fn;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, JoinSet};

/// How long the port may take to be free again, when a server was just dropped.
const PORT_RELEASE: Duration = Duration::from_secs(1);

/// Listens until it is dropped, which frees the port and closes every connection.
pub struct Server {
    port: u16,
    shared: Arc<Shared>,
    listener: Arc<Listener>,
    accepting: AbortHandle,
}

/// The open port. Taken out by [`Server`]'s drop: the port is then free without waiting for the
/// task that accepts connections to end.
struct Listener(Mutex<Option<TcpListener>>);

impl Listener {
    fn lock(&self) -> MutexGuard<'_, Option<TcpListener>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Server {
    /// Starts to listen. Must be called in a tokio runtime.
    ///
    /// It does without a network: the paired phones find it when there is one again. Only
    /// [`Server::invite`] needs one.
    pub async fn start(
        config: Config,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Request>), StartError> {
        let listener = listen(config.port).await?;
        let port = listener.local_addr()?.port();
        let devices = tokio::task::spawn_blocking(move || Devices::load(config.devices_file));
        let devices = devices.await.map_err(std::io::Error::other)?;
        let (requests, receiver) = mpsc::unbounded_channel();
        let shared = Shared::new(config.computer, config.language, devices, requests);
        let shared = Arc::new(shared);
        let listener = Arc::new(Listener(Mutex::new(Some(listener))));
        let accepting = tokio::spawn(accept(listener.clone(), shared.clone())).abort_handle();
        tracing::info!(port, "the phone remote is on");
        let server = Self {
            port,
            shared,
            listener,
            accepting,
        };
        Ok((server, receiver))
    }

    /// What the phones show from now on. Never blocks.
    pub fn publish(&self, state: State) {
        let now = Instant::now();
        let shown = &self.shared.shown;
        shown.send_if_modified(|shown| shown.publish(state, now));
    }

    /// The addresses to choose from, the most likely one first. VPNs, Docker and WSL come last,
    /// or not at all.
    pub fn addresses(&self) -> Vec<Address> {
        net::addresses()
    }

    /// A new invitation at `address` (the first one by default); the previous one stops working.
    pub fn invite(&self, address: Option<&Address>) -> Result<Pairing, StartError> {
        let ip = match address {
            Some(address) => address.ip,
            None => self.addresses().first().ok_or(StartError::NoNetwork)?.ip,
        };
        let (code, expires_at) = self.shared.devices.invite(Instant::now())?;
        // After the #: a browser keeps it for itself, no request and no log ever holds it.
        let url = match self.port {
            80 => format!("http://{ip}/#{code}"),
            port => format!("http://{ip}:{port}/#{code}"),
        };
        Ok(Pairing { url, expires_at })
    }

    /// Takes the invitation back, when its QR code is no longer shown.
    pub fn cancel_invitation(&self) {
        self.shared.devices.cancel_invitation();
    }

    pub fn devices(&self) -> Vec<Device> {
        self.shared.devices.list()
    }

    /// Forgets a phone, and disconnects it at once.
    pub fn remove(&self, id: &str) {
        // The file is written before this returns: the phone must not come back after a crash.
        if self.shared.devices.remove(id) {
            self.shared.tell_devices();
        }
    }

    pub fn set_language(&self, language: Language) {
        self.shared.shown.send_if_modified(|shown| {
            let changed = shown.language != language;
            shown.language = language;
            changed
        });
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.listener.lock().take();
        // The connections belong to this task, and end with it.
        self.accepting.abort();
        self.shared.devices.close();
        tracing::info!("the phone remote is off");
    }
}

async fn listen(port: u16) -> Result<TcpListener, StartError> {
    let start = Instant::now();
    loop {
        match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            Ok(listener) => return Ok(listener),
            // Windows says PermissionDenied of a port that another program keeps for itself.
            Err(e) if matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) => {
                if start.elapsed() >= PORT_RELEASE {
                    return Err(match e.kind() {
                        // Below 1024 on Linux: not taken, but not ours to have.
                        ErrorKind::PermissionDenied if cfg!(unix) => e.into(),
                        _ => StartError::PortTaken(port),
                    });
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

async fn accept(listener: Arc<Listener>, shared: Arc<Shared>) {
    let mut connections = JoinSet::new();
    loop {
        let accepted = poll_fn(|cx| match &*listener.lock() {
            Some(listener) => listener.poll_accept(cx).map(Some),
            None => Poll::Ready(None),
        });
        let accepted = tokio::select! {
            Some(_) = connections.join_next() => continue,
            accepted = accepted => accepted,
        };
        match accepted {
            None => return,
            Some(Ok((stream, peer))) => {
                if !net::is_local(peer.ip()) {
                    tracing::debug!("refused a connection from outside the local network");
                    continue;
                }
                let Some(slot) = shared.limits.connect(peer.ip(), Instant::now()) else {
                    tracing::debug!("refused a connection: too many of them");
                    continue;
                };
                let shared = shared.clone();
                connections.spawn(async move {
                    http::serve(stream, peer, shared).await;
                    drop(slot);
                });
            }
            Some(Err(error)) => {
                // Out of file handles, most likely: it passes.
                tracing::warn!(%error, "cannot accept a connection");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}
