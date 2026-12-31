//! The server as a phone meets it: over the network, with a real connection.
use dz_core::{AlbumRef, ArtistRef, Track};
use dz_remote::{
    Added, Address, Answer, Command, Config, GuestRequest, Language, Query, Refused, Request,
    Server, StartError, State,
};
use futures_util::{SinkExt, StreamExt};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::{Ipv4Addr, TcpListener as StdListener};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use x25519_dalek::{x25519, X25519_BASEPOINT_BYTES};

/// Long enough for a busy machine; nothing waits this long when all is well.
const SOON: Duration = Duration::from_secs(10);

type Requests = UnboundedReceiver<Request>;

/// What the servers of all the tests log, down to the last detail.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// One for the whole program: a subscriber of one test would miss the lines that another test
/// reached first.
fn log() -> &'static Log {
    static LOG: OnceLock<Log> = OnceLock::new();
    LOG.get_or_init(|| {
        let log = Log::default();
        let writer = log.clone();
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .init();
        log
    })
}

async fn start_at(dir: &Path, port: u16) -> Result<(Server, Requests), StartError> {
    log();
    let config = Config {
        port,
        devices_file: dir.join("phones.json"),
        computer: "Bureau".into(),
        language: Language::English,
    };
    Server::start(config).await
}

async fn start(dir: &Path) -> (Server, Requests) {
    start_at(dir, 0).await.unwrap()
}

/// The code and the port of a new invitation. It is made for this computer itself: the tests do
/// not need a network.
fn invite(server: &Server) -> (String, u16) {
    let here = Address {
        ip: Ipv4Addr::LOCALHOST.into(),
        interface: "lo".into(),
    };
    let url = server.invite(Some(&here)).unwrap().url;
    let (address, code) = url.split_once("/#").unwrap();
    let port = address.rsplit(':').next().unwrap().parse().unwrap();
    (code.to_owned(), port)
}

fn sign(key: &[u8], purpose: &str, nonce: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
    mac.update(purpose.as_bytes());
    mac.update(nonce);
    mac.finalize().into_bytes().to_vec()
}

fn xor(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.iter().zip(b).map(|(a, b)| a ^ b).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let byte = |i| u8::from_str_radix(&text[i..i + 2], 16).unwrap();
    (0..text.len()).step_by(2).map(byte).collect()
}

struct Phone {
    socket: WebSocketStream<TcpStream>,
    nonce: Vec<u8>,
    /// All that was received, as it came.
    heard: String,
}

#[derive(Clone)]
struct Paired {
    device: String,
    secret: Vec<u8>,
}

impl Phone {
    async fn connect(port: u16) -> Self {
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let mut request = format!("ws://127.0.0.1:{port}/ws")
            .into_client_request()
            .unwrap();
        let origin = format!("http://127.0.0.1:{port}").parse().unwrap();
        request.headers_mut().insert("Origin", origin);
        let agent = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X)"
            .parse()
            .unwrap();
        request.headers_mut().insert("User-Agent", agent);
        let (socket, _) = tokio_tungstenite::client_async(request, stream)
            .await
            .unwrap();
        let mut phone = Phone {
            socket,
            nonce: Vec::new(),
            heard: String::new(),
        };
        let first = phone.hear().await.unwrap();
        if first["t"] == "challenge" {
            phone.nonce = unhex(first["nonce"].as_str().unwrap());
        } else {
            assert_eq!(first, json!({"t": "refused", "why": "busy"}));
        }
        phone
    }

    async fn say(&mut self, message: Value) {
        // The server may have hung up: what it said last tells.
        let _ = self.socket.send(Message::text(message.to_string())).await;
    }

    /// The next message; None once the connection is closed.
    async fn hear(&mut self) -> Option<Value> {
        loop {
            match timeout(SOON, self.socket.next()).await.expect("silence") {
                Some(Ok(Message::Text(text))) => {
                    self.heard.push_str(&text);
                    return Some(serde_json::from_str(&text).unwrap());
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    /// The next message of this kind, whatever comes before it.
    async fn hear_a(&mut self, kind: &str) -> Value {
        loop {
            let message = self.hear().await.expect("closed");
            if message["t"] == kind {
                return message;
            }
        }
    }

    fn pair_message(&self, code: &str) -> Value {
        json!({"t": "pair", "proof": hex(&sign(code.as_bytes(), "pair", &self.nonce)), "before": null})
    }

    /// Asks for a code for the home screen ("home") or for our name ("move"), and uncovers it.
    async fn code_for(&mut self, way: &str, paired: &Paired) -> String {
        self.say(json!({"t": way})).await;
        let home = self.hear_a(way).await;
        let nonce = unhex(home["nonce"].as_str().unwrap());
        let mask = sign(&Sha256::digest(&paired.secret), "home", &nonce);
        let hidden = unhex(home["code"].as_str().unwrap());
        String::from_utf8(xor(&hidden, &mask)).unwrap()
    }

    async fn pair(port: u16, code: &str) -> (Self, Paired) {
        Self::pair_again(port, code, None).await
    }

    /// Pairs a phone that was `before`, as far as it remembers.
    async fn pair_again(port: u16, code: &str, before: Option<&Paired>) -> (Self, Paired) {
        let mut phone = Self::connect(port).await;
        let mut message = phone.pair_message(code);
        if let Some(before) = before {
            message["before"] = phone.hello_message(before);
        }
        phone.say(message).await;
        let paired = phone.hear_a("paired").await;
        let hidden = unhex(paired["secret"].as_str().unwrap());
        let secret = xor(&hidden, &sign(code.as_bytes(), "secret", &phone.nonce));
        let device = paired["device"].as_str().unwrap().to_owned();
        phone.hear_a("welcome").await;
        (phone, Paired { device, secret })
    }

    fn hello_message(&self, paired: &Paired) -> Value {
        let hash = Sha256::digest(&paired.secret);
        let proof = xor(&paired.secret, &sign(&hash, "hello", &self.nonce));
        json!({"t": "hello", "device": paired.device, "proof": hex(&proof)})
    }

    async fn come_back(port: u16, paired: &Paired) -> Self {
        let mut phone = Self::connect(port).await;
        phone.say(phone.hello_message(paired)).await;
        phone
    }
}

/// The next request that is not about who is connected.
async fn next_request(requests: &mut Requests) -> Request {
    loop {
        match timeout(SOON, requests.recv())
            .await
            .expect("no request")
            .unwrap()
        {
            Request::Devices(_) | Request::Party(_) => {}
            request => return request,
        }
    }
}

async fn http(port: u16, request: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request = request.replace("{port}", &port.to_string());
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let _ = timeout(SOON, stream.read_to_end(&mut answer)).await;
    String::from_utf8_lossy(&answer).into_owned()
}

fn playing() -> State {
    let track = |id| Track {
        id,
        title: format!("Track {id}"),
        artists: vec![ArtistRef {
            name: "Someone".into(),
            ..ArtistRef::default()
        }],
        album: AlbumRef::default(),
        isrc: Some("ISRC-SECRET".into()),
        track_token: Some("TOKEN-SECRET".into()),
        ..Track::default()
    };
    State {
        track: Some(track(1)),
        playing: false,
        position_ms: 5000,
        duration_ms: 200_000,
        volume: 0.5,
        queue: Arc::new(vec![track(1), track(2)]),
        index: Some(0),
        signed_in: true,
        online: true,
        ..State::default()
    }
}

#[tokio::test]
async fn the_page_is_served_with_its_protections() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (_, port) = invite(&server);
    let page = http(
        port,
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("<html lang=\"en\">") && !page.contains("{build}"));
    // Nothing of the computer before the phone is paired.
    assert!(!page.contains("Bureau"));
    let headers = page.split("\r\n\r\n").next().unwrap().to_lowercase();
    for header in [
        "default-src 'none'",
        "frame-ancestors 'none'",
        "x-content-type-options: nosniff",
        "referrer-policy: no-referrer",
    ] {
        assert!(headers.contains(header), "{header}");
    }
    assert!(!headers.contains("access-control") && !headers.contains("unsafe"));

    // What the page asks for is there.
    let body = page.split_once("\r\n\r\n").unwrap().1;
    let files = body
        .split('"')
        .filter(|s| s.starts_with('/') && s.contains('.'));
    let files: Vec<_> = files.collect();
    assert!(files.contains(&"/app.js"));
    for file in files {
        let request =
            format!("GET {file} HTTP/1.1\r\nHost: 127.0.0.1:{{port}}\r\nConnection: close\r\n\r\n");
        assert!(
            http(port, &request).await.starts_with("HTTP/1.1 200"),
            "{file}"
        );
    }
    for (request, status) in [
        ("GET /../Cargo.toml", "404"),
        ("GET /pictures/x", "404"),
        ("POST /", "405"),
        ("GET /ws", "403"),
    ] {
        let answer = http(
            port,
            &format!("{request} HTTP/1.1\r\nHost: 127.0.0.1:{{port}}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status}")),
            "{request}: {answer}"
        );
        assert!(answer.to_lowercase().contains("content-security-policy"));
    }
}

#[tokio::test]
async fn other_sites_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (_, port) = invite(&server);
    let get = "GET / HTTP/1.1\r\nConnection: close\r\n";
    let ws = "GET /ws HTTP/1.1\r\nConnection: close, Upgrade\r\nUpgrade: websocket\r\n\
        Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    let own = "Host: 127.0.0.1:{port}\r\n";
    for (start, headers, status) in [
        (get, String::new(), "421"),
        (get, "Host: evil.example:{port}\r\n".into(), "421"),
        (get, "Host: localhost:{port}\r\n".into(), "421"),
        (get, "Host: 127.0.0.1\r\n".into(), "421"),
        (get, format!("{own}Host: evil.example\r\n"), "421"),
        (get, format!("{own}Origin: http://evil.example\r\n"), "403"),
        (ws, own.into(), "403"),
        (ws, format!("{own}Origin: null\r\n"), "403"),
        (ws, format!("{own}Origin: http://evil.example\r\n"), "403"),
        (
            ws,
            format!("{own}Origin: https://127.0.0.1:{{port}}\r\n"),
            "403",
        ),
        (ws, format!("{own}Origin: http://127.0.0.1\r\n"), "403"),
        (
            ws,
            "Host: evil.example:{port}\r\nOrigin: http://evil.example:{port}\r\n".into(),
            "421",
        ),
    ] {
        let answer = http(port, &format!("{start}{headers}\r\n")).await;
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status}")),
            "{headers}: {answer}"
        );
    }
}

#[tokio::test]
async fn a_phone_is_paired_and_comes_back_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    server.publish(playing());
    let (code, port) = invite(&server);
    let (mut phone, paired) = Phone::pair(port, &code).await;
    let state = phone.hear_a("state").await;
    assert_eq!(state["track"]["title"], "Track 1");
    assert_eq!(state["queue"]["total"], 2);
    let devices = server.devices();
    assert_eq!((devices.len(), devices[0].name.as_str()), (1, "iPhone"));
    assert!(devices[0].connected);
    let told = timeout(SOON, requests.recv()).await.unwrap();
    assert!(matches!(told, Some(Request::Devices(d)) if d == devices));

    // A second one, with a code of its own; both get the news.
    let (other_code, _) = invite(&server);
    let (mut other, _) = Phone::pair(port, &other_code).await;
    other.hear_a("state").await;
    let quieter = State {
        volume: 0.25,
        ..playing()
    };
    server.publish(quieter);
    for phone in [&mut phone, &mut other] {
        assert_eq!(
            phone.hear().await.unwrap(),
            json!({"t": "state", "volume": 250})
        );
    }

    drop(server);
    assert!(phone.hear().await.is_none());
    let (server, _requests) = start(dir.path()).await;
    assert_eq!(server.devices().len(), 2);
    let (_, port) = invite(&server);
    let mut phone = Phone::come_back(port, &paired).await;
    assert_eq!(phone.hear().await.unwrap()["computer"], "Bureau");
}

#[tokio::test]
async fn a_code_that_is_used_cancelled_or_wrong_opens_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    server.publish(playing());
    let (used, port) = invite(&server);
    let _phone = Phone::pair(port, &used).await;
    let (cancelled, _) = invite(&server);
    server.cancel_invitation();
    let (replaced, _) = invite(&server);
    let _current = invite(&server);
    for code in [&used, &cancelled, &replaced, "0000000000000000000000000z"] {
        let mut phone = Phone::connect(port).await;
        phone.say(phone.pair_message(code)).await;
        let refused = json!({"t": "refused", "why": "code"});
        assert_eq!(phone.hear().await, Some(refused));
        assert_eq!(phone.hear().await, None);
    }
    assert_eq!(server.devices().len(), 1);
}

#[tokio::test]
async fn without_a_proof_nothing_is_said_nor_done() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    server.publish(playing());
    let (_code, port) = invite(&server);
    for message in [
        json!({"t": "next"}),
        json!({"t": "library", "id": 1}),
        json!({"t": "home"}),
        json!({"t": "hello"}),
        json!("nonsense"),
    ] {
        let mut phone = Phone::connect(port).await;
        phone.say(message).await;
        assert_eq!(phone.hear().await, None);
    }
    let someone = Paired {
        device: "someone".into(),
        secret: vec![7; 32],
    };
    let mut phone = Phone::come_back(port, &someone).await;
    let refused = json!({"t": "refused", "why": "device"});
    assert_eq!(phone.hear().await, Some(refused));
    assert!(requests.try_recv().is_err());

    // After a few of these, not even a try.
    for _ in 0..7 {
        Phone::come_back(port, &someone).await.hear().await;
    }
    assert!(Phone::connect(port).await.nonce.is_empty());
}

#[tokio::test]
async fn a_removed_phone_is_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (mut phone, paired) = Phone::pair(port, &code).await;
    phone.hear_a("state").await;
    server.remove(&paired.device);
    phone.say(json!({"t": "next"})).await;
    assert_eq!(phone.hear().await, Some(json!({"t": "removed"})));
    assert_eq!(phone.hear().await, None);
    assert!(server.devices().is_empty());
    let mut again = Phone::come_back(port, &paired).await;
    assert_eq!(again.hear().await.unwrap()["why"], "device");
    while let Ok(request) = requests.try_recv() {
        assert!(matches!(request, Request::Devices(_)), "{request:?}");
    }

    // A phone can also leave by itself.
    let (code, _) = invite(&server);
    let (mut phone, _) = Phone::pair(port, &code).await;
    phone.say(json!({"t": "forget"})).await;
    phone.hear_a("removed").await;
    assert!(server.devices().is_empty());
}

#[tokio::test]
async fn the_home_screen_gets_a_way_in_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (mut phone, paired) = Phone::pair(port, &code).await;
    let code = phone.code_for("home", &paired).await;
    // The app closes its own code: this one stays.
    server.cancel_invitation();
    let (_at_home, home) = Phone::pair(port, &code).await;
    assert_eq!(home.device, paired.device);
    assert_ne!(home.secret, paired.secret);
    assert_eq!(server.devices().len(), 1);
    // Each of its two secrets uncovers what is said to who holds it.
    let mut at_home = Phone::come_back(port, &home).await;
    let code = at_home.code_for("home", &home).await;
    Phone::pair(port, &code).await;
}

/// What a phone was told is on the disk already: DeezRust may be killed right after.
#[tokio::test]
async fn a_phone_and_its_icon_come_back_when_deezrust_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (phone, paired) = Phone::pair(port, &code).await;
    drop((phone, server));
    // The remote was turned off and on.
    let (server, _requests) = start(dir.path()).await;
    let (_, port) = invite(&server);
    let mut phone = Phone::come_back(port, &paired).await;
    let code = phone.code_for("home", &paired).await;
    let (_icon, home) = Phone::pair(port, &code).await;

    // The files as they are now, with the server still there: it had no time to close.
    let left = tempfile::tempdir().unwrap();
    for name in ["phones.json", "phones.bak"] {
        std::fs::copy(dir.path().join(name), left.path().join(name)).unwrap();
        let file = std::fs::read_to_string(left.path().join(name)).unwrap();
        assert!(file.contains("homeHash"), "{name}");
    }
    let (server, _requests) = start(left.path()).await;
    let (_, port) = invite(&server);
    for way in [&paired, &home] {
        Phone::come_back(port, way).await.hear_a("welcome").await;
    }
}

/// The disk refused for a while: the phone is saved without having to come back.
#[tokio::test]
async fn the_server_saves_again_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["phones.json", "phones.bak"].map(|name| dir.path().join(name));
    let (server, _requests) = start(dir.path()).await;
    for file in &files {
        let _ = std::fs::remove_file(file);
        std::fs::create_dir(file).unwrap();
        std::fs::write(file.join("in the way"), "").unwrap();
    }
    let (code, port) = invite(&server);
    let (_phone, paired) = Phone::pair(port, &code).await;
    for file in &files {
        std::fs::remove_dir_all(file).unwrap();
    }
    let saved = async {
        while !files.iter().all(|file| {
            std::fs::read_to_string(file).is_ok_and(|text| text.contains(&paired.device))
        }) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(SOON, saved).await.expect("never saved");
}

/// An icon of the home screen without a code, that asks to join: `half` is its half of the key.
/// Returns what it now has in common with the server.
async fn ask_to_join(port: u16, half: [u8; 32]) -> (Phone, [u8; 32]) {
    let mut icon = Phone::connect(port).await;
    let public = x25519(half, X25519_BASEPOINT_BYTES);
    icon.say(json!({"t": "ask", "key": hex(&public)})).await;
    let theirs: [u8; 32] = unhex(icon.hear_a("asked").await["key"].as_str().unwrap())
        .try_into()
        .unwrap();
    let both = Sha256::new().chain_update(public).chain_update(theirs);
    let key = sign(&x25519(half, theirs), "join", &both.finalize());
    (icon, key.try_into().unwrap())
}

fn uncover(message: &Value, field: &str, key: &[u8]) -> String {
    let mask = sign(key, "home", &unhex(message["nonce"].as_str().unwrap()));
    String::from_utf8(xor(&unhex(message[field].as_str().unwrap()), &mask)).unwrap()
}

#[tokio::test]
async fn an_icon_joins_the_phone_it_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (mut phone, paired) = Phone::pair(port, &code).await;
    let (mut icon, key) = ask_to_join(port, [7; 32]).await;

    // The phone hears of it, with the number that the icon shows.
    let question = phone.hear_a("join").await;
    let number = u32::from_be_bytes(sign(&key, "number", &[0; 32])[..4].try_into().unwrap());
    let number = format!("{:04}", number % 10_000);
    let kept = Sha256::digest(&paired.secret);
    assert_eq!(uncover(&question, "number", &kept), number);

    // Another one takes its place: the answer to the first is worth nothing.
    let (mut second, key_of_second) = ask_to_join(port, [8; 32]).await;
    assert_eq!(icon.hear().await.unwrap(), json!({"t": "declined"}));
    let id = question["id"].as_str().unwrap();
    phone.say(json!({"t": "join", "id": id, "yes": true})).await;
    let question = phone.hear_a("join").await;
    let id = question["id"].as_str().unwrap().to_owned();

    // The phone puts the icon to sleep while the person says yes in the browser.
    second.socket.close(None).await.unwrap();
    phone.say(json!({"t": "join", "id": id, "yes": true})).await;
    assert_eq!(phone.hear_a("join").await, json!({"t": "join"}));
    let (mut second, again) = ask_to_join(port, [8; 32]).await;
    assert_eq!(again, key_of_second);
    let accepted = second.hear_a("accepted").await;
    let code = uncover(&accepted, "code", &again);
    let (_home, home) = Phone::pair(port, &code).await;
    assert_eq!(home.device, paired.device);
    assert_ne!(home.secret, paired.secret);
    assert_eq!(server.devices().len(), 1);
    for (heard, secret) in [(&second.heard, &code), (&phone.heard, &number)] {
        assert!(!heard.contains(secret.as_str()));
    }

    // It joined that phone, and goes with it.
    server.remove(&paired.device);
    let mut home = Phone::come_back(port, &home).await;
    let refused = json!({"t": "refused", "why": "device"});
    assert_eq!(home.hear().await.unwrap(), refused);
}

#[tokio::test]
async fn an_icon_that_is_refused_stays_out() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (mut phone, _) = Phone::pair(port, &code).await;
    for half in [[1; 32], [2; 32]] {
        let (mut icon, _) = ask_to_join(port, half).await;
        // What it says without an answer opens nothing.
        icon.say(json!({"t": "toggle"})).await;
        icon.say(json!({"t": "home"})).await;
        let question = phone.hear_a("join").await;
        let id = question["id"].as_str().unwrap();
        phone
            .say(json!({"t": "join", "id": id, "yes": false}))
            .await;
        assert_eq!(icon.hear().await.unwrap(), json!({"t": "declined"}));
        assert_eq!(icon.hear().await, None);
        assert_eq!(phone.hear_a("join").await, json!({"t": "join"}));
    }
    // No third time for now, nor with a key that gives the result away.
    for half in [hex(&[9; 32]), hex(&[0; 32])] {
        let mut icon = Phone::connect(port).await;
        icon.say(json!({"t": "ask", "key": half})).await;
        let refused = json!({"t": "refused", "why": "busy"});
        assert_eq!(icon.hear().await.unwrap(), refused);
    }
    assert_eq!(server.devices().len(), 1);
}

#[tokio::test]
async fn a_phone_keeps_its_ways_in() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (mut phone, first) = Phone::pair(port, &code).await;
    let code = phone.code_for("home", &first).await;
    let (_, icon) = Phone::pair(port, &code).await;
    let code = phone.code_for("move", &first).await;
    let (_, named) = Phone::pair(port, &code).await;

    // Another address, where it scans again; then the name, that still knows it.
    let (code, _) = invite(&server);
    let (mut phone, scanned) = Phone::pair(port, &code).await;
    assert_eq!(server.devices().len(), 2);
    let code = phone.code_for("move", &scanned).await;
    let (_, again) = Phone::pair_again(port, &code, Some(&named)).await;
    assert_eq!(server.devices().len(), 1);

    drop(server);
    let (server, _requests) = start_at(dir.path(), port).await.unwrap();
    let ways = [&first, &icon, &named, &scanned, &again];
    for way in ways {
        Phone::come_back(port, way).await.hear_a("welcome").await;
    }
    server.remove(&server.devices()[0].id);
    for way in ways {
        let refused = json!({"t": "refused", "why": "device"});
        assert_eq!(
            Phone::come_back(port, way).await.hear().await,
            Some(refused)
        );
    }
}

/// What a page of 1.3.0, still open on a phone, reads: it goes by `t`, and by `build` of the
/// welcome to load itself again.
#[tokio::test]
async fn a_phone_of_1_3_0_comes_back_after_the_update() {
    let dir = tempfile::tempdir().unwrap();
    let secret: Vec<u8> = (0..32).collect();
    let file = json!({"devices": [{
        "id": "5f0c9a1be37d42688c1f6b0d9e2a7415", "name": "iPhone",
        "pairedAt": 1_798_680_000, "lastSeen": 1_798_683_600,
        "hash": hex(&Sha256::digest(&secret)),
    }]});
    std::fs::write(dir.path().join("phones.json"), file.to_string()).unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (_, port) = invite(&server);
    let device = "5f0c9a1be37d42688c1f6b0d9e2a7415".into();
    let mut phone = Phone::come_back(port, &Paired { device, secret }).await;
    let welcome = phone.hear().await.unwrap();
    assert_eq!(
        (&welcome["t"], &welcome["computer"]),
        (&json!("welcome"), &json!("Bureau"))
    );
    let page = http(
        port,
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
    )
    .await;
    let build = welcome["build"].as_str().unwrap();
    assert!(page.contains(&format!("content=\"{build}\"")));
    assert!(phone.heard.contains(&format!("\"build\":\"{build}\"")));
}

#[tokio::test]
async fn phones_that_could_not_be_read_are_not_sent_away() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("phones.json")).unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (_, port) = invite(&server);
    let someone = Paired {
        device: "someone".into(),
        secret: vec![7; 32],
    };
    // More often than a stranger may try: it is not held against them.
    for _ in 0..10 {
        let mut phone = Phone::come_back(port, &someone).await;
        assert_eq!(phone.hear().await, None);
    }
    assert!(server.devices().is_empty());
}

#[tokio::test]
async fn orders_and_questions_reach_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (mut phone, _) = Phone::pair(port, &code).await;
    phone.say(json!({"t": "from another version"})).await;
    phone.say(json!({"t": "seek", "ms": 1234})).await;
    let request = next_request(&mut requests).await;
    assert!(matches!(request, Request::Command(Command::Seek(1234))));

    phone
        .say(json!({"t": "search", "id": 7, "text": "neon"}))
        .await;
    let Request::Query { query, reply } = next_request(&mut requests).await else {
        panic!("not a query");
    };
    assert_eq!(query, Query::Search("neon".into()));
    reply.send(Answer::Failed("Offline".into())).unwrap();
    let answer = phone.hear_a("answer").await;
    assert_eq!(answer, json!({"t": "answer", "id": 7, "failed": "Offline"}));

    phone.say(json!({"t": "library", "id": 8})).await;
    let Request::Query { reply, .. } = next_request(&mut requests).await else {
        panic!("not a query");
    };
    drop(reply);
    let answer = phone.hear_a("answer").await;
    assert_eq!(answer, json!({"t": "answer", "id": 8, "failed": ""}));
}

/// The phone takes its own change back when it hears the answer: the queue must be there before.
#[tokio::test]
async fn an_order_is_answered_after_what_it_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    server.publish(playing());
    let (code, port) = invite(&server);
    let (mut phone, _) = Phone::pair(port, &code).await;
    phone.hear_a("state").await;
    let remove = |id: u32| json!({"t": "remove", "id": id, "index": 0, "track": "7"});
    for (id, volume) in [(1, 0.25), (2, 0.75)] {
        phone.say(remove(id)).await;
        let Request::Order { command, reply } = next_request(&mut requests).await else {
            panic!("not an order");
        };
        assert_eq!(command, Command::RemoveFromQueue { index: 0, track: 7 });
        server.publish(State {
            volume,
            ..playing()
        });
        reply.send(true).unwrap();
        let state = phone.hear().await.unwrap();
        assert_eq!(state["volume"], volume * 1000.0);
        let answer = json!({"t": "answer", "id": id, "done": true});
        assert_eq!(phone.hear().await, Some(answer));
    }

    // Refused, or left without an answer.
    for id in [3, 4] {
        phone.say(remove(id)).await;
        let Request::Order { reply, .. } = next_request(&mut requests).await else {
            panic!("not an order");
        };
        if id == 3 {
            reply.send(false).unwrap();
        } else {
            drop(reply);
        }
        let answer = json!({"t": "answer", "id": id, "done": false});
        assert_eq!(phone.hear_a("answer").await, answer);
    }

    // A page of 1.3.0 asks for no answer.
    phone
        .say(json!({"t": "remove", "index": 0, "track": "7"}))
        .await;
    let request = next_request(&mut requests).await;
    assert!(matches!(
        request,
        Request::Command(Command::RemoveFromQueue { index: 0, track: 7 })
    ));
}

#[tokio::test]
async fn no_secret_goes_over_the_network_nor_to_the_logs() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    server.publish(playing());
    let (code, port) = invite(&server);
    let (mut phone, paired) = Phone::pair(port, &code).await;
    phone.hear_a("state").await;
    let source = json!({"kind": "album", "id": "3"});
    phone
        .say(json!({"t": "tracks", "id": 1, "source": source}))
        .await;
    let Request::Query { reply, .. } = next_request(&mut requests).await else {
        panic!("not a query");
    };
    reply
        .send(Answer::Tracks(playing().queue.to_vec()))
        .unwrap();
    phone.hear_a("answer").await;
    let mut back = Phone::come_back(port, &paired).await;
    back.hear_a("state").await;
    let home = back.code_for("home", &paired).await;
    assert_eq!(home.len(), code.len());
    server.remove(&paired.device);
    phone.hear_a("removed").await;

    // All the tests write to it: none of them may leave a secret there.
    let log = String::from_utf8(log().0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("a phone was paired"), "{log}");
    let secret = hex(&paired.secret);
    for (place, text) in [("wire", &phone.heard), ("wire", &back.heard), ("log", &log)] {
        for hidden in ["SECRET", code.as_str(), home.as_str(), secret.as_str()] {
            assert!(!text.contains(hidden), "{hidden} on the {place}");
        }
    }
}

#[tokio::test]
async fn a_phone_that_misbehaves_is_disconnected() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (mut phone, paired) = Phone::pair(port, &code).await;
    phone
        .say(json!({"t": "search", "id": 1, "text": "x".repeat(5000)}))
        .await;
    while phone.hear().await.is_some() {}

    let mut phone = Phone::come_back(port, &paired).await;
    for _ in 0..500 {
        phone.say(json!({"t": "next"})).await;
    }
    while phone.hear().await.is_some() {}
    let mut orders = 0;
    while let Ok(request) = requests.try_recv() {
        orders += usize::from(matches!(request, Request::Command(_)));
    }
    assert!((1..200).contains(&orders), "{orders} orders");
}

#[tokio::test]
async fn silent_and_numerous_connections_are_closed() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (_, port) = invite(&server);
    // One that never says who it is, one that never ends its request.
    let silent = async { Phone::connect(port).await.hear().await };
    let slow = http(port, "GET / HTTP/1.1\r\nHost: 127");
    let (silent, slow) = tokio::join!(silent, slow);
    assert_eq!(silent, None);
    assert!(!slow.contains("200"));

    let mut streams = Vec::new();
    for _ in 0..60 {
        streams.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    let mut closed = 0;
    for stream in &mut streams {
        let read = timeout(Duration::from_millis(100), stream.read(&mut [0; 1])).await;
        closed += usize::from(read.is_ok());
    }
    assert!(closed >= 20, "{closed} closed");
}

#[tokio::test]
async fn dropping_the_server_frees_its_port_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (code, port) = invite(&server);
    let (mut phone, paired) = Phone::pair(port, &code).await;
    let taken = start_at(dir.path(), port).await;
    assert!(matches!(taken, Err(StartError::PortTaken(p)) if p == port));
    drop(server);
    // As a new server would, but without waiting.
    let next = StdListener::bind((Ipv4Addr::UNSPECIFIED, port));
    #[cfg(windows)]
    next.expect("the port is free");
    #[cfg(not(windows))]
    drop(next);
    while phone.hear().await.is_some() {}
    let (_server, _requests) = start_at(dir.path(), port).await.unwrap();
    let mut phone = Phone::come_back(port, &paired).await;
    phone.hear_a("welcome").await;
}

// ---- the party ----

/// The code of the party.
fn party_code(server: &Server) -> String {
    let here = Address {
        ip: Ipv4Addr::LOCALHOST.into(),
        interface: "lo".into(),
    };
    let url = server.party_url(&here).unwrap();
    let (address, code) = url.split_once("/soiree#").unwrap();
    assert!(address.starts_with("http://127.0.0.1:"));
    code.to_owned()
}

/// A port to connect to, whatever the invitations.
fn port_of(server: &Server) -> u16 {
    let port = invite(server).1;
    server.cancel_invitation();
    port
}

#[derive(Clone)]
struct GuestKey {
    guest: String,
    secret: Vec<u8>,
}

fn guest_proof(code: &str, nonce: &[u8]) -> String {
    hex(&sign(code.as_bytes(), "party", nonce))
}

impl Phone {
    async fn join(port: u16, code: &str, name: &str) -> (Self, GuestKey) {
        let mut phone = Self::connect(port).await;
        let proof = guest_proof(code, &phone.nonce);
        phone
            .say(json!({"t": "guest", "proof": proof, "name": name}))
            .await;
        let joined = phone.hear().await.unwrap();
        assert_eq!(joined["t"], "joined", "{joined}");
        let hidden = unhex(joined["secret"].as_str().unwrap());
        let mask = sign(code.as_bytes(), "party secret", &phone.nonce);
        let key = GuestKey {
            guest: joined["guest"].as_str().unwrap().into(),
            secret: xor(&hidden, &mask),
        };
        (phone, key)
    }

    fn guest_back_message(&self, key: &GuestKey) -> Value {
        let hash = Sha256::digest(&key.secret);
        let proof = xor(&key.secret, &sign(&hash, "party hello", &self.nonce));
        json!({"t": "guestBack", "guest": key.guest, "proof": hex(&proof)})
    }

    async fn guest_back(port: u16, key: &GuestKey) -> Self {
        let mut phone = Self::connect(port).await;
        phone.say(phone.guest_back_message(key)).await;
        phone
    }

    /// What a new connection that says this first gets.
    async fn first_words(port: u16, message: impl FnOnce(&Phone) -> Value) -> Value {
        let mut phone = Self::connect(port).await;
        phone.say(message(&phone)).await;
        phone.hear().await.unwrap()
    }
}

async fn guest_request(requests: &mut Requests) -> GuestRequest {
    match next_request(requests).await {
        Request::Guest(request) => request,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn guests_search_add_and_take_back() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    let port = port_of(&server);
    server.publish(playing());
    assert!(server.start_party() && server.start_party());
    let code = party_code(&server);
    let (mut lea, _) = Phone::join(port, &code, " Léa ").await;
    let (_tom, _) = Phone::join(port, &code, "Tom").await;
    let state = lea.hear_a("state").await;
    assert_eq!(state["name"], "Léa");

    lea.say(json!({"t": "search", "id": 1, "text": " daft "}))
        .await;
    let GuestRequest::Search { text, reply } = guest_request(&mut requests).await else {
        panic!("not a search");
    };
    assert_eq!(text, "daft");
    reply.send(Some(playing().queue.to_vec())).unwrap();
    let found = lea.hear_a("answer").await;
    assert_eq!(found["tracks"][0]["title"], "Track 1");

    for (id, answer, said) in [
        (2, Added::Yes, "yes"),
        (3, Added::Refused(Refused::Waiting), "waiting"),
        (4, Added::Refused(Refused::Full), "full"),
    ] {
        lea.say(json!({"t": "add", "id": id, "track": "2"})).await;
        let GuestRequest::Add {
            guest,
            track,
            reply,
        } = guest_request(&mut requests).await
        else {
            panic!("not a track");
        };
        assert_eq!(track, 2);
        let guests = server.party().unwrap().guests;
        assert_eq!(guests.iter().find(|g| g.id == guest).unwrap().name, "Léa");
        // What it changed is told first.
        server.publish(State {
            position_ms: 10_000 * u64::from(id == 2),
            asked: Arc::new(vec![(1, guest)]),
            ..playing()
        });
        reply.send(answer).unwrap();
        if id == 2 {
            let state = lea.hear_a("state").await;
            assert_eq!(state["mine"][0]["track"]["id"], "2");
            assert_eq!(state["mine"][0]["by"], json!({"name": "Léa", "me": true}));
        }
        let answer = lea.hear_a("answer").await;
        assert_eq!(answer, json!({"t": "answer", "id": id, "added": said}));
    }

    lea.say(json!({"t": "takeBack", "id": 5, "track": "2"}))
        .await;
    let GuestRequest::TakeBack { track, reply, .. } = guest_request(&mut requests).await else {
        panic!("not taken back");
    };
    assert_eq!(track, 2);
    reply.send(true).unwrap();
    assert_eq!(lea.hear_a("answer").await["done"], true);
}

/// Every message that the page of the remote sends, and some that do not exist.
#[tokio::test]
async fn a_guest_is_refused_everything_else() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    let port = port_of(&server);
    server.publish(playing());
    server.start_party();
    let (mut guest, key) = Phone::join(port, &party_code(&server), "Léa").await;
    guest.hear_a("state").await;
    let entry = json!({"index": 1, "track": "2"});
    let source = json!({"kind": "favourites"});
    let owners = [
        json!({"t": "home"}),
        json!({"t": "move"}),
        json!({"t": "forget"}),
        json!({"t": "join", "id": "1", "yes": true}),
        json!({"t": "party", "id": 1, "on": false}),
        json!({"t": "party", "id": 1, "on": true}),
        json!({"t": "partyCode"}),
        json!({"t": "sendAway", "id": 1, "guest": key.guest}),
        json!({"t": "play"}),
        json!({"t": "pause"}),
        json!({"t": "toggle"}),
        json!({"t": "next"}),
        json!({"t": "previous"}),
        json!({"t": "seek", "ms": 1000}),
        json!({"t": "volume", "value": 0.5}),
        json!({"t": "muted", "on": true}),
        json!({"t": "shuffle", "on": true}),
        json!({"t": "repeat", "mode": "all"}),
        json!({"t": "favourite", "track": "1", "on": true}),
        json!({"t": "jump", "index": 1, "track": "2"}),
        json!({"t": "remove", "index": 1, "track": "2"}),
        json!({"t": "remove", "id": 1, "index": 1, "track": "2"}),
        json!({"t": "place", "id": 1, "index": 1, "track": "2", "to": "next"}),
        json!({"t": "place", "id": 1, "index": 1, "track": "2", "to": {"after": entry}}),
        json!({"t": "clear", "id": 1, "playing": entry, "total": 3}),
        json!({"t": "addAll", "id": 1, "source": source, "next": true}),
        json!({"t": "start", "source": source}),
        json!({"t": "start", "source": {"kind": "track", "id": "1"}}),
        json!({"t": "startAt", "source": source, "track": "1"}),
        json!({"t": "playNext", "track": "1"}),
        json!({"t": "enqueue", "track": "1"}),
        json!({"t": "library", "id": 1}),
        json!({"t": "tracks", "id": 1, "source": source}),
    ];
    let others = [
        json!({"t": "guest", "proof": "", "name": ""}),
        json!({"t": "hello", "device": "", "proof": ""}),
        json!({"t": "ask", "key": hex(&[9; 32])}),
        json!({"t": "whatever"}),
        json!({"t": "search", "id": 1, "text": ""}),
        json!({"t": "search", "id": 1, "text": "a".repeat(300)}),
        json!({"t": "search", "id": 1, "text": "a", "source": source}),
        json!({"t": "add", "id": 1, "track": "2", "guest": "someone"}),
        json!({"t": "add", "id": 1, "track": "../2"}),
        json!({"t": "ping", "more": 1}),
        json!(["play"]),
        json!("ping"),
    ];
    for message in owners.into_iter().chain(others) {
        guest.say(message.clone()).await;
        let answer = guest.hear().await.expect("closed");
        assert_eq!(answer, json!({"t": "denied"}), "{message}");
    }
    // Nothing of it reached the app, which has the next good one first.
    guest
        .say(json!({"t": "search", "id": 7, "text": "a"}))
        .await;
    assert!(matches!(
        next_request(&mut requests).await,
        Request::Guest(GuestRequest::Search { .. })
    ));
    assert!(server.party().is_some());
    assert!(server.devices().is_empty());
}

#[tokio::test]
async fn ending_the_party_cuts_the_guests_off_for_good() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    let (pairing, port) = invite(&server);
    let (mut owner, _) = Phone::pair(port, &pairing).await;
    server.publish(playing());
    server.start_party();
    let code = party_code(&server);
    let (mut lea, lea_key) = Phone::join(port, &code, "Léa").await;
    let (mut tom, tom_key) = Phone::join(port, &code, "Tom").await;
    // A reload, or a locked screen.
    drop(tom);
    tom = Phone::guest_back(port, &tom_key).await;
    assert_eq!(tom.hear_a("state").await["name"], "Tom");
    // One waits for an answer.
    lea.say(json!({"t": "add", "id": 1, "track": "2"})).await;
    let GuestRequest::Add { reply, .. } = guest_request(&mut requests).await else {
        panic!("not a track");
    };

    server.end_party();
    assert!(server.party().is_none());
    for guest in [&mut lea, &mut tom] {
        guest.hear_a("over").await;
        guest.say(json!({"t": "add", "id": 2, "track": "2"})).await;
        assert_eq!(guest.hear().await, None);
    }
    let _ = reply.send(Added::Yes);
    let over = json!({"t": "refused", "why": "over"});
    let try_all = async || {
        for key in [&lea_key, &tom_key] {
            let back = Phone::first_words(port, |phone| phone.guest_back_message(key)).await;
            assert_eq!(back, over);
        }
        let new = |phone: &Phone| json!({"t": "guest", "proof": guest_proof(&code, &phone.nonce), "name": ""});
        assert_eq!(Phone::first_words(port, new).await, over);
    };
    try_all().await;
    // The next party is another one.
    server.start_party();
    assert_ne!(party_code(&server), code);
    try_all().await;
    // The owner's phone was there all along; and the guests were never written anywhere.
    owner.say(json!({"t": "ping"})).await;
    owner.hear_a("pong").await;
    let kept = std::fs::read_to_string(dir.path().join("phones.json")).unwrap();
    for secret in [&lea_key.guest, "Léa", &code] {
        assert!(!kept.contains(secret), "{kept}");
    }
    while let Ok(request) = requests.try_recv() {
        assert!(!matches!(request, Request::Guest(_)), "{request:?}");
    }
}

#[tokio::test]
async fn a_guest_does_not_become_an_owner_nor_the_other_way_round() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let (pairing, port) = invite(&server);
    let (_owner, paired) = Phone::pair(port, &pairing).await;
    server.start_party();
    let code = party_code(&server);
    let (_lea, key) = Phone::join(port, &code, "Léa").await;
    let (pairing, _) = invite(&server);
    let refused = |why: &str| json!({"t": "refused", "why": why});
    let sent = |key: &[u8], purpose: &str, phone: &Phone| hex(&sign(key, purpose, &phone.nonce));

    // The code of the party, to pair.
    let first = Phone::first_words(port, |phone| phone.pair_message(&code)).await;
    assert_eq!(first, refused("code"));
    let first = Phone::first_words(
        port,
        |phone| json!({"t": "pair", "proof": sent(code.as_bytes(), "party", phone), "before": null}),
    );
    assert_eq!(first.await, refused("code"));
    // What a guest holds, to come back as a phone, even under the name of one.
    for device in [&key.guest, &paired.device] {
        let guest = Paired {
            device: device.clone(),
            secret: key.secret.clone(),
        };
        let first = Phone::first_words(port, |phone| phone.hello_message(&guest)).await;
        assert_eq!(first, refused("device"));
    }
    // A pairing merges what the phone was before: a guest was nothing.
    let guest = Paired {
        device: key.guest.clone(),
        secret: key.secret.clone(),
    };
    let (_phone, new) = Phone::pair_again(port, &pairing, Some(&guest)).await;
    assert_ne!(new.device, key.guest);
    assert_eq!(server.devices().len(), 2);

    // And the code of a pairing is not one of a party, nor is it used up by who tries.
    let (pairing, _) = invite(&server);
    let first = Phone::first_words(
        port,
        |phone| json!({"t": "guest", "proof": guest_proof(&pairing, &phone.nonce), "name": ""}),
    );
    assert_eq!(first.await, refused("over"));
    Phone::pair(port, &pairing).await;
    let first = Phone::first_words(port, |phone| {
        phone.guest_back_message(&GuestKey {
            guest: paired.device.clone(),
            secret: paired.secret.clone(),
        })
    });
    assert_eq!(first.await, refused("over"));
}

#[tokio::test]
async fn an_owners_phone_runs_the_party() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    let (pairing, port) = invite(&server);
    let (mut owner, paired) = Phone::pair(port, &pairing).await;
    // Without an account, there is nothing to add.
    owner.say(json!({"t": "party", "id": 1, "on": true})).await;
    assert_eq!(owner.hear_a("answer").await["done"], false);
    server.publish(playing());
    owner.hear_a("state").await;
    owner.say(json!({"t": "partyCode"})).await;
    assert_eq!(owner.hear_a("partyCode").await, json!({"t": "partyCode"}));

    owner.say(json!({"t": "party", "id": 2, "on": true})).await;
    let state = owner.hear_a("state").await;
    assert_eq!(state["party"]["guests"], json!([]));
    assert_eq!(owner.hear_a("answer").await["done"], true);
    let code = party_code(&server);

    // The QR code comes hidden, and it is the one that leads to the party.
    owner.say(json!({"t": "partyCode"})).await;
    let drawn = owner.hear_a("partyCode").await;
    let nonce = unhex(drawn["nonce"].as_str().unwrap());
    let hidden = unhex(drawn["modules"].as_str().unwrap());
    let hash = Sha256::digest(&paired.secret);
    let masks = (0..).flat_map(|n| sign(&hash, &format!("party code {n}"), &nonce));
    let modules: Vec<u8> = hidden.iter().zip(masks).map(|(a, b)| a ^ b).collect();
    let url = format!("http://127.0.0.1:{port}/soiree#{code}");
    let expected = qrcode::QrCode::new(url).unwrap();
    assert_eq!(drawn["size"], expected.width());
    for (n, colour) in expected.to_colors().into_iter().enumerate() {
        let dark = modules[n / 8] >> (7 - n % 8) & 1 == 1;
        assert_eq!(dark, colour == qrcode::Color::Dark);
    }

    let (mut lea, key) = Phone::join(port, &code, "Léa").await;
    let state = owner.hear_a("state").await;
    let guest = json!({"id": key.guest, "name": "Léa", "here": true});
    assert_eq!(state["party"]["guests"], json!([guest]));
    server.publish(State {
        asked: Arc::new(vec![(1, key.guest.clone())]),
        ..playing()
    });
    let state = owner.hear_a("state").await;
    assert_eq!(state["party"]["asked"], json!([[1, key.guest]]));

    owner
        .say(json!({"t": "sendAway", "id": 3, "guest": key.guest}))
        .await;
    assert_eq!(owner.hear_a("answer").await["done"], true);
    lea.hear_a("sentAway").await;
    assert_eq!(lea.hear().await, None);
    let back = Phone::first_words(port, |phone| phone.guest_back_message(&key)).await;
    assert_eq!(back, json!({"t": "refused", "why": "sentAway"}));
    owner.say(json!({"t": "party", "id": 4, "on": false})).await;
    assert_eq!(owner.hear_a("answer").await["done"], true);
    assert!(server.party().is_none());

    let mut told = Vec::new();
    while let Ok(request) = requests.try_recv() {
        if let Request::Party(party) = request {
            told.push(party.map(|p| p.guests.len()));
        }
    }
    assert_eq!(told, [Some(0), Some(1), Some(0), None]);
    // Listening to all of it gives nothing to come in with.
    let log = String::from_utf8_lossy(&log().0.lock().unwrap()).into_owned();
    for secret in [code, hex(&key.secret), hex(&paired.secret)] {
        assert!(!owner.heard.contains(&secret) && !lea.heard.contains(&secret));
        assert!(!log.contains(&secret), "logged");
    }
}

#[tokio::test]
async fn a_guest_is_told_only_what_their_page_shows() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _requests) = start(dir.path()).await;
    let port = port_of(&server);
    server.start_party();
    let code = party_code(&server);
    let (_tom, tom) = Phone::join(port, &code, "Tom").await;
    server.publish(State {
        favourite: true,
        volume: 0.42,
        asked: Arc::new(vec![(1, tom.guest.clone())]),
        ..playing()
    });
    let (mut lea, _) = Phone::join(port, &code, "<b>Léa</b>").await;
    let state = lea.hear_a("state").await;
    let names =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    let expected = [
        "accent", "by", "duration", "language", "limit", "mine", "more", "name", "next", "playing",
        "position", "ready", "t", "track",
    ];
    assert_eq!(names(&state), expected);
    let next = &state["next"][0];
    assert_eq!(names(next), ["by", "place", "track"]);
    assert_eq!(next["by"], json!({"name": "Tom", "me": false}));
    let track = ["artists", "cover", "id", "secs", "title"];
    assert_eq!(names(&next["track"]), track);
    assert_eq!(state["mine"], json!([]));
    for hidden in ["SECRET", "Bureau", &tom.guest, &code] {
        assert!(!lea.heard.contains(hidden), "{hidden}");
    }
}

#[tokio::test]
async fn a_guest_who_asks_too_much_waits() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut requests) = start(dir.path()).await;
    let port = port_of(&server);
    server.publish(playing());
    server.start_party();
    let (mut lea, _) = Phone::join(port, &party_code(&server), "Léa").await;
    let answering = tokio::spawn(async move {
        let mut searches = 0;
        while let Some(request) = requests.recv().await {
            if let Request::Guest(GuestRequest::Search { reply, .. }) = request {
                searches += 1;
                let _ = reply.send(None);
            }
        }
        searches
    });
    let mut slow = 0;
    for id in 0..40 {
        lea.say(json!({"t": "search", "id": id, "text": "a"})).await;
        let answer = lea.hear_a("answer").await;
        assert_eq!(answer["id"], id);
        slow += usize::from(answer["slow"] == true);
    }
    drop((lea, server));
    let searches: usize = timeout(SOON, answering).await.unwrap().unwrap();
    assert_eq!(searches + slow, 40);
    assert!(slow > 0 && searches >= 8, "{searches} went through");
}
