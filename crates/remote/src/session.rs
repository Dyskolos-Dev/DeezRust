//! One phone, over its WebSocket: it proves who it is, then gets the state and gives orders.
use crate::api::{Answer, Query, Request};
use crate::assets::BUILD;
use crate::crypto::{self, Bytes32};
use crate::devices::{device_name, Admitted};
use crate::limits::Bucket;
use crate::shared::Shared;
use crate::wire::{self, First, Refusal, Told, Wanted};
use futures_util::{SinkExt, StreamExt};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use tokio::time::{self, timeout};
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// The longest message a phone has any reason to send.
const LARGEST_MESSAGE: usize = 4 * 1024;
/// For the phone to say who it is.
const INTRODUCTION: Duration = Duration::from_secs(5);
/// For the phone to take one message: past it, it is gone or asleep.
const SLOW: Duration = Duration::from_secs(10);
const GOODBYE: Duration = Duration::from_secs(2);
const PING: Duration = Duration::from_secs(10);
/// Without a sign of life for this long (a pong is one), the phone is gone.
const SILENCE: Duration = Duration::from_secs(30);
/// At most one update of the state in this time.
const PACE: Duration = Duration::from_millis(100);
/// Messages of a phone: at once, then per second. A finger on the volume sends about ten. Pings
/// count, from the first one: each has an answer, kept in memory until the phone reads it.
const BURST: f64 = 60.0;
const PER_SECOND: f64 = 25.0;
/// Questions of a phone waiting for the app.
const QUESTIONS: usize = 4;
const PATIENCE: Duration = Duration::from_secs(30);

struct Phone<S> {
    socket: WebSocketStream<S>,
    allowed: Bucket,
}

/// The connection is over: closed, broken, too slow, or not behaving.
struct Over;

impl<S: AsyncRead + AsyncWrite + Unpin> Phone<S> {
    async fn send(&mut self, message: Message) -> Result<(), Over> {
        match timeout(SLOW, self.socket.send(message)).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(Over),
        }
    }

    async fn say(&mut self, text: impl Into<String>) -> Result<(), Over> {
        self.send(Message::text(text.into())).await
    }

    /// The next message: its text, or None for a ping or a pong. Can be dropped and called again.
    async fn next(&mut self) -> Result<Option<String>, Over> {
        let message = self.socket.next().await;
        if !self.allowed.take(Instant::now()) {
            tracing::debug!("a phone talks too much: disconnected");
            return Err(Over);
        }
        match message {
            Some(Ok(Message::Text(text))) => Ok(Some(text.as_str().to_owned())),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => Ok(None),
            _ => Err(Over),
        }
    }
}

/// Tells the app when the phone leaves, however that happens.
struct Presence {
    shared: Arc<Shared>,
    connection: u64,
}

impl Drop for Presence {
    fn drop(&mut self) {
        self.shared.devices.leave(self.connection);
        self.shared.tell_devices();
    }
}

pub async fn run<S>(stream: S, peer: IpAddr, user_agent: &str, shared: Arc<Shared>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let config = WebSocketConfig::default()
        .max_message_size(Some(LARGEST_MESSAGE))
        .max_frame_size(Some(LARGEST_MESSAGE));
    let socket = WebSocketStream::from_raw_socket(stream, Role::Server, Some(config)).await;
    let allowed = Bucket::new(BURST, PER_SECOND, Instant::now());
    let mut phone = Phone { socket, allowed };
    if let Ok(Some((admitted, news))) = introduce(&mut phone, peer, user_agent, &shared).await {
        let _presence = Presence {
            shared: shared.clone(),
            connection: admitted.connection,
        };
        shared.tell_devices();
        // Before the phone hears that it is paired: it must still be after a power cut.
        let saving = shared.clone();
        let _ = tokio::task::spawn_blocking(move || saving.devices.save()).await;
        let _ = converse(&mut phone, admitted, news, &shared).await;
    }
    // Said properly, and what was on its way is read: otherwise the system drops the connection
    // at once, and the phone never reads our last words.
    let goodbye = async {
        if phone.socket.close(None).await.is_ok() {
            while phone.next().await.is_ok() {}
        }
    };
    let _ = timeout(GOODBYE, goodbye).await;
}

/// Lets the phone in, if it proves that it may, with what it must be told first.
async fn introduce<S: AsyncRead + AsyncWrite + Unpin>(
    phone: &mut Phone<S>,
    peer: IpAddr,
    user_agent: &str,
    shared: &Shared,
) -> Result<Option<(Admitted, Option<String>)>, Over> {
    if !shared.limits.may_try(peer, Instant::now()) {
        phone.say(wire::refused(Refusal::Busy)).await?;
        return Ok(None);
    }
    let nonce: Bytes32 = crypto::random().map_err(|_| Over)?;
    phone.say(wire::challenge(&crypto::hex(&nonce))).await?;
    let first = async {
        loop {
            if let Some(text) = phone.next().await? {
                return Ok(text);
            }
        }
    };
    let first = timeout(INTRODUCTION, first).await.map_err(|_| Over)??;
    let now = Instant::now();
    let refusal = match serde_json::from_str(&first).map_err(|_| Over)? {
        First::Hello { proof } => match shared.devices.hello(&proof, &nonce) {
            Some(admitted) => return Ok(Some((admitted, None))),
            None => Refusal::Device,
        },
        First::Pair { proof, before } => {
            let name = device_name(user_agent);
            let devices = &shared.devices;
            let paired = devices.pair(&proof, &nonce, &name, before.as_ref(), now);
            match paired.map_err(|_| Over)? {
                Some(paired) => {
                    tracing::info!(%name, "a phone was paired");
                    let secret = crypto::hex(&paired.hidden_secret);
                    let news = wire::paired(&paired.admitted.device, &secret);
                    return Ok(Some((paired.admitted, Some(news))));
                }
                None => Refusal::Code,
            }
        }
    };
    shared.limits.failed(peer, now);
    phone.say(wire::refused(refusal)).await?;
    Ok(None)
}

/// Until the phone leaves, or is removed.
async fn converse<S: AsyncRead + AsyncWrite + Unpin>(
    phone: &mut Phone<S>,
    mut admitted: Admitted,
    news: Option<String>,
    shared: &Shared,
) -> Result<(), Over> {
    if let Some(news) = news {
        phone.say(news).await?;
    }
    phone.say(wire::welcome(&shared.computer, &BUILD)).await?;

    let mut shown = shared.shown.subscribe();
    let mut told = Told::default();
    let mut stale = true;
    let mut next_update = time::Instant::now();
    let mut heard = time::Instant::now();
    let mut ping = time::interval(PING);
    // Dropped with the connection: nothing goes on for a phone that left.
    let mut questions = JoinSet::new();
    loop {
        tokio::select! {
            // First of all: a removed phone gives no more orders.
            biased;
            _ = &mut admitted.removed => {
                phone.say(wire::REMOVED).await?;
                return Err(Over);
            }
            () = time::sleep_until(heard + SILENCE) => return Err(Over),
            message = phone.next() => {
                heard = time::Instant::now();
                let Some(text) = message? else { continue };
                // One that makes no sense comes from another version of the page: skipped.
                match wire::read(&text) {
                    None => {}
                    Some(Wanted::Pong) => phone.say(wire::PONG).await?,
                    Some(Wanted::Home) => {
                        let code = shared.devices.invite_home(&admitted.device, Instant::now());
                        let nonce = crypto::random().map_err(|_| Over)?;
                        let code = crypto::hide(&code.map_err(|_| Over)?, &admitted.key, &nonce);
                        phone.say(wire::home(&crypto::hex(&nonce), &code)).await?;
                    }
                    Some(Wanted::Forget) => {
                        shared.devices.remove(&admitted.device);
                    }
                    Some(Wanted::Command(command)) => {
                        shared.ask(Request::Command(command));
                    }
                    Some(Wanted::Query(id, _)) if questions.len() >= QUESTIONS => {
                        phone.say(wire::answer(id, None)).await?;
                    }
                    Some(Wanted::Query(id, query)) => {
                        let answer = ask(shared, query);
                        questions.spawn(async move { (id, answer.await) });
                    }
                }
            }
            Some(answered) = questions.join_next() => {
                let (id, answer) = answered.map_err(|_| Over)?;
                phone.say(wire::answer(id, answer)).await?;
            }
            changed = shown.changed(), if !stale => {
                changed.map_err(|_| Over)?;
                stale = true;
            }
            () = time::sleep_until(next_update), if stale => {
                stale = false;
                let update = told.update(&shown.borrow_and_update(), Instant::now());
                if let Some(update) = update {
                    phone.say(update).await?;
                    next_update = time::Instant::now() + PACE;
                }
            }
            _ = ping.tick() => phone.send(Message::Ping(Default::default())).await?,
        }
    }
}

/// The app's answer; None when it gives none in time.
fn ask(shared: &Shared, query: Query) -> impl std::future::Future<Output = Option<Answer>> {
    let (reply, answer) = oneshot::channel();
    shared.ask(Request::Query { query, reply });
    async move { timeout(PATIENCE, answer).await.ok()?.ok() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Language;
    use crate::devices::Devices;
    use tokio::io::AsyncWriteExt;

    /// Each ping is answered, and the answers wait in memory for who does not read them.
    #[tokio::test]
    async fn a_flood_of_pings_is_cut_short() {
        let dir = tempfile::tempdir().unwrap();
        let devices = Devices::load(dir.path().join("phones.json"));
        let (requests, _receiver) = tokio::sync::mpsc::unbounded_channel();
        let shared = Shared::new("".into(), Language::English, devices, requests);
        let (server, mut stranger) = tokio::io::duplex(1024);
        let serving = run(server, [127, 0, 0, 1].into(), "", Arc::new(shared));
        let flooding = async {
            // 125 bytes, masked with zeros.
            let mut ping = [0; 131];
            ping[..2].copy_from_slice(&[0x89, 0x80 | 125]);
            let mut taken = 0;
            while taken < 20_000 && stranger.write_all(&ping).await.is_ok() {
                taken += 1;
            }
            taken
        };
        let ((), taken) = tokio::join!(serving, flooding);
        // The library reads 128 KiB ahead: about a thousand of them.
        assert!(taken < 2000, "{taken} pings were read");
    }
}
