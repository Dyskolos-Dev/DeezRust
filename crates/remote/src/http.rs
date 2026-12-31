//! One connection: HTTP for the files of the web app, or a WebSocket for the remote itself.
use crate::api::Language;
use crate::assets::{self, BUILD};
use crate::net;
use crate::session;
use crate::shared::Shared;
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::service::service_fn;
use hyper::upgrade::OnUpgrade;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

/// For the headers of a request to come, from the end of the last one.
const NEXT_REQUEST: Duration = Duration::from_secs(5);
/// For a connection to load what it needs, whatever the pace of the phone: a browser opens
/// another one if it wants more.
const LOADING: Duration = Duration::from_secs(30);
const LARGEST_HEADERS: usize = 16 * 1024;

type Reply = Response<Full<Bytes>>;

/// A WebSocket to open once its request is answered.
struct Upgrade {
    connection: OnUpgrade,
    user_agent: String,
}

/// Serves the files that are asked for, then the WebSocket if one is.
pub async fn serve(stream: TcpStream, peer: SocketAddr, shared: Arc<Shared>) {
    let Ok(local) = stream.local_addr() else {
        return;
    };
    // Small messages, at once.
    let _ = stream.set_nodelay(true);
    let upgrade = Mutex::new(None);
    let service = service_fn(|request| {
        let reply = answer(request, local, peer, &shared, &upgrade);
        async { Ok::<_, Infallible>(reply) }
    });
    let connection = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(NEXT_REQUEST)
        .max_buf_size(LARGEST_HEADERS)
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    // Too slow, or badly spoken: closed without a word.
    if !matches!(tokio::time::timeout(LOADING, connection).await, Ok(Ok(()))) {
        return;
    }
    let upgrade = upgrade.into_inner().unwrap_or_else(|e| e.into_inner());
    if let Some(upgrade) = upgrade {
        if let Ok(connection) = upgrade.connection.await {
            let connection = TokioIo::new(connection);
            session::run(connection, peer.ip(), local, &upgrade.user_agent, shared).await;
        }
    }
}

fn answer(
    mut request: Request<Incoming>,
    local: SocketAddr,
    peer: SocketAddr,
    shared: &Shared,
    upgrade: &Mutex<Option<Upgrade>>,
) -> Reply {
    let policy = &policy(local, shared.host());
    if let Err(status) = check_origin(&request, local, shared.host()) {
        return empty(status, policy);
    }
    if !shared.limits.request(peer.ip(), Instant::now()) {
        return empty(StatusCode::TOO_MANY_REQUESTS, policy);
    }
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return empty(StatusCode::METHOD_NOT_ALLOWED, policy);
    }
    if request.uri().path() == "/ws" {
        let Some(key) = websocket_key(&request) else {
            return empty(StatusCode::BAD_REQUEST, policy);
        };
        let mut reply = empty(StatusCode::SWITCHING_PROTOCOLS, policy);
        let headers = reply.headers_mut();
        headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
        headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        headers.insert(header::SEC_WEBSOCKET_ACCEPT, key);
        let user_agent = one(request.headers(), header::USER_AGENT).unwrap_or_default();
        let user_agent = user_agent.to_owned();
        *upgrade.lock().unwrap_or_else(|e| e.into_inner()) = Some(Upgrade {
            connection: hyper::upgrade::on(&mut request),
            user_agent,
        });
        return reply;
    }
    // Only who knows the name gets here: a page of the internet cannot tell that we exist.
    if request.uri().path() == HERE && one(request.headers(), header::HOST) == shared.host() {
        let mut reply = picture(HERE_PICTURE.into(), policy);
        let headers = reply.headers_mut();
        let anyone = HeaderValue::from_static("cross-origin");
        headers.insert("cross-origin-resource-policy", anyone);
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return reply;
    }
    file(&request, policy, shared.language())
}

/// Shows that our name leads here: the web app, opened at our address, loads it by the name. A
/// picture because its size is all that a page may read of what comes from elsewhere: no other
/// site is let in for it (`web/link.js` knows its size).
const HERE: &str = "/here.svg";
const HERE_PICTURE: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="47" height="80" viewBox="0 0 47 80"/>"#;

/// Refuses what our own page would not have sent: another site using the phone's or this
/// computer's browser to reach us.
///
/// We go by our address and by `name`, exactly. Any other name is one that someone else's DNS
/// points at us (DNS rebinding).
fn check_origin<T>(
    request: &Request<T>,
    local: SocketAddr,
    name: Option<&str>,
) -> Result<(), StatusCode> {
    // Only proxies are asked for whole URLs.
    if request.uri().authority().is_some() {
        return Err(StatusCode::MISDIRECTED_REQUEST);
    }
    let headers = request.headers();
    let ours = |host: &&str| net::is_own_address(host, local) || Some(*host) == name;
    let host = one(headers, header::HOST).filter(ours);
    let host = host.ok_or(StatusCode::MISDIRECTED_REQUEST)?;
    let websocket = request.uri().path() == "/ws";
    let origin_needed = websocket || headers.contains_key(header::ORIGIN);
    let origin = one(headers, header::ORIGIN).and_then(|o| o.strip_prefix("http://"));
    // The web app opened by our name falls back on the address when the name fails.
    let own_page = origin == Some(host) || (websocket && origin.is_some() && origin == name);
    if origin_needed && !own_page {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

/// The value of a header that is there once.
fn one(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

/// The answer to the key of a well-formed WebSocket request.
fn websocket_key<T>(request: &Request<T>) -> Option<HeaderValue> {
    let headers = request.headers();
    let has = |name, word: &str| {
        let words = one(headers, name).unwrap_or_default().split(',');
        words
            .into_iter()
            .any(|w| w.trim().eq_ignore_ascii_case(word))
    };
    let valid = request.method() == Method::GET
        && has(header::CONNECTION, "upgrade")
        && has(header::UPGRADE, "websocket")
        && has(header::SEC_WEBSOCKET_VERSION, "13");
    let key = one(headers, header::SEC_WEBSOCKET_KEY).filter(|_| valid)?;
    HeaderValue::from_str(&derive_accept_key(key.as_bytes())).ok()
}

fn picture(drawn: String, policy: &str) -> Reply {
    let mut reply = empty(StatusCode::OK, policy);
    *reply.body_mut() = Full::new(drawn.into());
    let kind = HeaderValue::from_static("image/svg+xml");
    reply.headers_mut().insert(header::CONTENT_TYPE, kind);
    reply
}

fn file(request: &Request<Incoming>, policy: &str, language: Language) -> Reply {
    let path = request.uri().path();
    if let Some(drawn) = assets::draw(path) {
        return picture(drawn, policy);
    }
    let Some(asset) = assets::find(path) else {
        return empty(StatusCode::NOT_FOUND, policy);
    };
    let tag = format!("\"{}-{}\"", *BUILD, crate::wire::language(language));
    let known = one(request.headers(), header::IF_NONE_MATCH) == Some(&tag);
    let mut reply = if known {
        empty(StatusCode::NOT_MODIFIED, policy)
    } else {
        let mut reply = empty(StatusCode::OK, policy);
        *reply.body_mut() = Full::new(asset.content(language));
        reply
    };
    let headers = reply.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(asset.kind));
    if let Ok(tag) = HeaderValue::from_str(&tag) {
        headers.insert(header::ETAG, tag);
    }
    reply
}

/// What our pages may do. The covers come from Deezer; nothing else leaves this server, and no
/// other page may show it. Older Safaris do not take 'self' for the WebSocket.
fn policy(local: SocketAddr, name: Option<&str>) -> String {
    let (picture, socket) = match name {
        Some(name) => (format!(" http://{name}"), format!(" ws://{name}")),
        None => Default::default(),
    };
    format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; \
         img-src 'self' https://*.dzcdn.net{picture}; connect-src 'self' ws://{local}{socket}; \
         manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    )
}

/// An answer without a body, with the headers that every answer has.
fn empty(status: StatusCode, policy: &str) -> Reply {
    let mut reply = Response::new(Full::default());
    *reply.status_mut() = status;
    let headers = reply.headers_mut();
    if let Ok(policy) = HeaderValue::from_str(policy) {
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    let fixed = [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
        // Asked again each time, which costs nothing here: never a stale page after an update.
        (header::CACHE_CONTROL, "no-cache"),
    ];
    for (name, value) in fixed {
        headers.insert(name, HeaderValue::from_static(value));
    }
    reply
}
