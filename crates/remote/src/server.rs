//! The server: it listens, and hands each connection to [`crate::http`].
use crate::api::*;
use crate::devices::Devices;
use crate::shared::Shared;
use crate::{http, name, net};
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
/// Between two looks at a file of phones that could not be read.
const RECOVERY: Duration = Duration::from_secs(5);

/// Listens until it is dropped, which frees the port and closes every connection.
pub struct Server {
    port: u16,
    shared: Arc<Shared>,
    listener: Arc<Listener>,
    /// Everything that runs for it.
    tasks: Vec<AbortHandle>,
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
        let accepting = tokio::spawn(accept(listener.clone(), shared.clone()));
        let recovering = tokio::spawn(recover(shared.clone()));
        tracing::info!(port, "the phone remote is on");
        let server = Self {
            port,
            shared,
            listener,
            tasks: vec![accepting.abort_handle(), recovering.abort_handle()],
        };
        Ok((server, receiver))
    }

    /// Has the phones find this computer by a name of its own, on top of its address: they stay
    /// paired when its address changes. Answers on UDP port 5353, which it shares, until this is
    /// dropped. Must be called in a tokio runtime, once.
    pub fn answer_to_name(&mut self) {
        let (shared, port) = (self.shared.clone(), self.port);
        let known = move || {
            let name = shared.devices.host()?;
            shared.answers_for(net::host(&name, port));
            Some(name)
        };
        // The phones that come from now on are told, unless the name cannot be read yet.
        let mut name = known();
        let answering = tokio::spawn(async move {
            loop {
                match name {
                    Some(name) => return name::answer_for(name).await,
                    None => tokio::time::sleep(Duration::from_secs(1)).await,
                }
                name = known();
            }
        });
        self.tasks.push(answering.abort_handle());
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
        let url = format!("http://{}/#{code}", net::host(ip, self.port));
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

    /// Starts a party, if none goes on: its guests may add tracks to the queue, and nothing else.
    /// False when that failed. [`Request::Party`] tells how it goes.
    pub fn start_party(&self) -> bool {
        self.shared.start_party()
    }

    /// Ends the party: every guest is disconnected, and cannot come back.
    pub fn end_party(&self) {
        self.shared.end_party();
    }

    pub fn party(&self) -> Option<Party> {
        self.shared.parties.party()
    }

    /// What the QR code of the guests holds: the same for all of them, as long as the party goes
    /// on. None without a party.
    pub fn party_url(&self, address: &Address) -> Option<String> {
        let (_, code) = self.shared.parties.code()?;
        Some(net::party_url(net::host(address.ip, self.port), &code))
    }

    /// Sends a guest away for the rest of the party.
    pub fn send_away(&self, guest: &str) {
        self.shared.send_away(guest);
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
        // The connections belong to one of these, and end with it.
        self.tasks.iter().for_each(AbortHandle::abort);
        self.shared.devices.close();
        self.shared.parties.end();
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

/// Reads the phones that could not be, and saves again what could not be.
async fn recover(shared: Arc<Shared>) {
    let mut sealed = shared.devices.is_sealed();
    loop {
        let trying = shared.clone();
        let read = tokio::task::spawn_blocking(move || {
            trying.devices.recover();
            !trying.devices.is_sealed()
        });
        if read.await.unwrap_or(false) && std::mem::take(&mut sealed) {
            shared.tell_devices();
        }
        tokio::time::sleep(RECOVERY).await;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto;
    use crate::devices::Purpose;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    async fn ask(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    /// Two computers of one person, on one network.
    #[tokio::test]
    async fn each_computer_has_a_name_that_the_other_refuses() {
        let start = |computer: &str| {
            let dir = tempfile::tempdir().unwrap();
            let config = Config {
                port: 0,
                devices_file: dir.path().join("phones.json"),
                computer: computer.into(),
                language: Language::English,
            };
            async move { (Server::start(config).await.unwrap(), dir) }
        };
        let ((one, _requests), dir) = start("DYSKOPC").await;
        let ((other, _other_requests), _dir) = start("DyskoROG").await;
        let name = |server: &Server| server.shared.devices.host().unwrap();
        let (ours, theirs) = (name(&one), name(&other));
        assert_ne!(ours, theirs);
        // Both answer for their name. The router gives one the address that the other had: the
        // phone that comes by a name, or by the address from the page at that name, gets nothing.
        let port = other.port;
        other.shared.answers_for(net::host(&theirs, port));
        let page = format!("{ours}:{port}");
        for (host, origin, status) in [
            (page.clone(), page.clone(), "421"),
            (format!("127.0.0.1:{port}"), page, "403"),
        ] {
            let headers = format!("Host: {host}\r\nOrigin: http://{origin}\r\n");
            let request = format!("GET /ws HTTP/1.1\r\nConnection: close\r\n{headers}\r\n");
            let answer = ask(port, &request).await;
            assert!(
                answer.starts_with(&format!("HTTP/1.1 {status}")),
                "{answer}"
            );
        }
        // The code of a move is only known to the computer that gave it.
        let here = Ipv4Addr::LOCALHOST.into();
        let (code, _) = one.shared.devices.invite(Instant::now()).unwrap();
        let nonce = [7; 32];
        let proof = crypto::hex(&crypto::sign(code.as_bytes(), "pair", &nonce));
        let pair = |server: &Server| {
            let devices = &server.shared.devices;
            let paired = devices.pair(&proof, &nonce, "", None, here, Instant::now());
            paired.unwrap().map(|paired| paired.admitted.device)
        };
        assert!(pair(&other).is_none());
        let device = pair(&one).unwrap();
        let home = Purpose::Name(device);
        let code = one.shared.devices.invite_again(home, here, Instant::now());
        let proof = crypto::hex(&crypto::sign(code.unwrap().as_bytes(), "pair", &nonce));
        let now = Instant::now();
        let taken = (other.shared.devices).pair(&proof, &nonce, "", None, here, now);
        assert!(taken.unwrap().is_none());
        // The name is kept with the phones.
        drop(one);
        let again = crate::devices::Devices::load(dir.path().join("phones.json"));
        assert_eq!(again.host(), Some(ours));
    }

    /// Everything but the answers on port 5353, which would depend on the network.
    #[tokio::test]
    async fn the_name_opens_what_the_address_does_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            port: 0,
            devices_file: dir.path().join("phones.json"),
            computer: "Bureau".into(),
            language: Language::English,
        };
        let (server, _requests) = Server::start(config).await.unwrap();
        let port = server.port;
        let name = server.shared.devices.host().unwrap();
        let get = |path: &str, headers: String| {
            let request = format!("GET {path} HTTP/1.1\r\nConnection: close\r\n{headers}\r\n");
            async move { ask(port, &request).await }
        };
        let host = |host: &str| format!("Host: {host}\r\n");
        let (by_name, by_address) = (format!("{name}:{port}"), format!("127.0.0.1:{port}"));

        // As long as we do not answer for it, it is a name like any other.
        let answer = get("/", host(&by_name)).await;
        assert!(answer.starts_with("HTTP/1.1 421"), "{answer}");

        server.shared.answers_for(by_name.clone());
        let page = get("/", host(&by_name)).await;
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        for wrong in [
            name.clone(),
            format!("{name}:{}", port ^ 1),
            format!("{name}.:{port}"),
            format!("x{name}:{port}"),
            format!("x.{name}:{port}"),
            format!("{name}.evil.example:{port}"),
            format!("deezrust-0000000000.local:{port}"),
            format!("evil.example:{port}"),
            format!("localhost:{port}"),
        ] {
            for path in ["/", "/here.svg"] {
                let answer = get(path, host(&wrong)).await;
                assert!(answer.starts_with("HTTP/1.1 421"), "{wrong}: {answer}");
            }
        }

        // The only thing that another site may show: for who knows the name, which is on no
        // page. It says nothing but that the name works.
        let here = get("/here.svg?1", host(&by_name)).await.to_lowercase();
        assert!(here.starts_with("http/1.1 200"), "{here}");
        assert!(here.contains("cross-origin-resource-policy: cross-origin"));
        assert!(!here.contains("access-control"));
        let hidden = get("/here.svg", host(&by_address)).await;
        assert!(hidden.starts_with("HTTP/1.1 404"), "{hidden}");
        for (path, own) in [("/", &by_name), ("/", &by_address), ("/icon.svg", &by_name)] {
            let answer = get(path, host(own)).await.to_lowercase();
            assert!(answer.contains("cross-origin-resource-policy: same-origin"));
        }

        // The page at the name may use the address; no other way round, nor for another file.
        let origin = |own: &str, from: &str| format!("Host: {own}\r\nOrigin: http://{from}\r\n");
        let answer = get("/app.js", origin(&by_address, &by_name)).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
        let answer = get("/here.svg", origin(&by_name, &by_address)).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
        let ws = |headers| {
            let request = format!(
                "GET /ws HTTP/1.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
                 Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
                 {headers}\r\n"
            );
            async move {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut status = [0; 12];
                stream.read_exact(&mut status).await.unwrap();
                String::from_utf8_lossy(&status[9..]).into_owned()
            }
        };
        assert_eq!(ws(origin(&by_name, &by_name)).await, "101");
        assert_eq!(ws(origin(&by_address, &by_name)).await, "101");
        assert_eq!(ws(origin(&by_address, &by_address)).await, "101");
        assert_eq!(ws(origin(&by_name, &by_address)).await, "403");
        let evil = format!("evil.example:{port}");
        assert_eq!(ws(origin(&by_name, &evil)).await, "403");
        assert_eq!(ws(origin(&evil, &by_name)).await, "421");
        assert_eq!(ws(host(&by_name)).await, "403");
    }
}
