//! One phone, over its WebSocket: it proves who it is, then gets the state and gives orders.
//!
//! What it proves decides of its role, here and once: a paired phone goes to [`converse`], a guest
//! of the party to [`entertain`]. The two share nothing but the socket: a guest's messages are
//! only ever read by [`wire::read_guest`], and never become a [`Wanted`].
use crate::api::{Added, Answer, GuestRequest, Query, Request};
use crate::assets::BUILD;
use crate::crypto::{self, Bytes32};
use crate::devices::{device_name, Admitted, Greeting, Purpose};
use crate::joining::Outcome;
use crate::limits::Bucket;
use crate::net;
use crate::party::{Entered, Leave};
use crate::shared::Shared;
use crate::wire::{self, First, GuestTold, GuestWants, Refusal, Told, Wanted};
use dz_core::Track;
use futures_util::{SinkExt, StreamExt};
use std::net::{IpAddr, SocketAddr};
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
/// Orders whose outcome it waits for: more than a hand gives before the first one is done.
const ORDERS: usize = 32;
const PATIENCE: Duration = Duration::from_secs(30);
/// What a guest asked and waits for.
const GUEST_QUESTIONS: usize = 4;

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

/// The same for a guest.
struct Visit {
    shared: Arc<Shared>,
    page: u64,
}

impl Drop for Visit {
    fn drop(&mut self) {
        self.shared.parties.leave(self.page);
        self.shared.tell_party();
    }
}

/// Who a phone proved to be, with what it must be told first.
enum Introduced {
    Phone(Admitted, Option<String>),
    Guest(Entered, Option<String>),
    Nobody,
}

/// `address`: ours, as the phone reached it.
pub async fn run<S>(
    stream: S,
    peer: IpAddr,
    address: SocketAddr,
    user_agent: &str,
    shared: Arc<Shared>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let config = WebSocketConfig::default()
        .max_message_size(Some(LARGEST_MESSAGE))
        .max_frame_size(Some(LARGEST_MESSAGE));
    let socket = WebSocketStream::from_raw_socket(stream, Role::Server, Some(config)).await;
    let allowed = Bucket::new(BURST, PER_SECOND, Instant::now());
    let mut phone = Phone { socket, allowed };
    match introduce(&mut phone, peer, user_agent, &shared).await {
        Ok(Introduced::Phone(admitted, news)) => {
            let _presence = Presence {
                shared: shared.clone(),
                connection: admitted.connection,
            };
            shared.tell_devices();
            // Before the phone hears that it is paired: it must still be after a power cut.
            let saving = shared.clone();
            let _ = tokio::task::spawn_blocking(move || saving.devices.save()).await;
            let _ = converse(&mut phone, admitted, (peer, address), news, &shared).await;
        }
        Ok(Introduced::Guest(entered, news)) => {
            let _visit = Visit {
                shared: shared.clone(),
                page: entered.page,
            };
            shared.tell_party();
            let _ = entertain(&mut phone, entered, peer, news, &shared).await;
        }
        Ok(Introduced::Nobody) | Err(Over) => {}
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

/// Lets the phone in, if it proves that it may.
async fn introduce<S: AsyncRead + AsyncWrite + Unpin>(
    phone: &mut Phone<S>,
    peer: IpAddr,
    user_agent: &str,
    shared: &Shared,
) -> Result<Introduced, Over> {
    if !shared.limits.may_try(peer, Instant::now()) {
        phone.say(wire::refused(Refusal::Busy)).await?;
        return Ok(Introduced::Nobody);
    }
    let nonce: Bytes32 = crypto::random().map_err(|_| Over)?;
    phone
        .say(wire::challenge(&crypto::hex(&nonce), &BUILD))
        .await?;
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
            Greeting::In(admitted) => return Ok(Introduced::Phone(admitted, None)),
            Greeting::Unknown => Refusal::Device,
            // Without a word: it comes back by itself, and will be known by then.
            Greeting::NotNow => return Ok(Introduced::Nobody),
        },
        First::Pair { proof, before } => {
            let name = device_name(user_agent);
            let devices = &shared.devices;
            let paired = devices.pair(&proof, &nonce, &name, before.as_ref(), peer, now);
            match paired.map_err(|_| Over)? {
                Some(paired) => {
                    tracing::info!(%name, "a phone was paired");
                    shared.joining.done(peer);
                    let secret = crypto::hex(&paired.hidden_secret);
                    let news = wire::paired(&paired.admitted.device, &secret);
                    return Ok(Introduced::Phone(paired.admitted, Some(news)));
                }
                None => Refusal::Code,
            }
        }
        First::Ask { key } => {
            wait_for_a_yes(phone, peer, &key, shared).await?;
            return Ok(Introduced::Nobody);
        }
        First::Guest { proof, name } => {
            let language = shared.language();
            let joined = (shared.parties).join(&proof, &nonce, &name, language, peer, now);
            match joined.map_err(|_| Over)? {
                Ok(joined) => {
                    let secret = crypto::hex(&joined.hidden_secret);
                    let news = wire::joined(&joined.entered.guest, &secret);
                    return Ok(Introduced::Guest(joined.entered, Some(news)));
                }
                Err(closed) => closed.into(),
            }
        }
        First::GuestBack { guest, proof } => match shared.parties.hello(&guest, &proof, &nonce) {
            Ok(entered) => return Ok(Introduced::Guest(entered, None)),
            Err(closed) => closed.into(),
        },
    };
    // Not a wrong proof: who has a right one may be told so.
    if !matches!(refusal, Refusal::Full | Refusal::SentAway) {
        shared.limits.failed(peer, now);
    }
    phone.say(wire::refused(refusal)).await?;
    Ok(Introduced::Nobody)
}

/// An icon of the home screen asks to join: until the person answers on the phone it is on. A
/// yes gives it a code, to pair with like any other.
async fn wait_for_a_yes<S: AsyncRead + AsyncWrite + Unpin>(
    phone: &mut Phone<S>,
    peer: IpAddr,
    key: &str,
    shared: &Shared,
) -> Result<(), Over> {
    let theirs = crypto::unhex(key).ok_or(Over)?;
    let mut changes = shared.joining.changes();
    let asked = shared.joining.ask(peer, &theirs, Instant::now());
    let Some(waiting) = asked.map_err(|_| Over)? else {
        return phone.say(wire::refused(Refusal::Busy)).await;
    };
    phone.say(wire::asked(&crypto::hex(&waiting.ours))).await?;
    let mut heard = time::Instant::now();
    let mut ping = time::interval(PING);
    loop {
        match shared.joining.outcome(&waiting, Instant::now()) {
            Outcome::NotYet => {}
            Outcome::Accepted(device) => {
                let purpose = Purpose::Home(device);
                let (nonce, code) = another_way_in(&waiting.key, purpose, peer, shared)?;
                return phone.say(wire::accepted(&nonce, &code)).await;
            }
            Outcome::Declined => return phone.say(wire::DECLINED).await,
        }
        tokio::select! {
            () = time::sleep_until(heard + SILENCE) => return Err(Over),
            message = phone.next() => {
                message?;
                heard = time::Instant::now();
            }
            changed = changes.changed() => changed.map_err(|_| Over)?,
            _ = ping.tick() => phone.send(Message::Ping(Default::default())).await?,
        }
    }
}

/// Until the phone leaves, or is removed. `peer` is its address, `address` ours.
async fn converse<S: AsyncRead + AsyncWrite + Unpin>(
    phone: &mut Phone<S>,
    mut admitted: Admitted,
    (peer, address): (IpAddr, SocketAddr),
    news: Option<String>,
    shared: &Shared,
) -> Result<(), Over> {
    if let Some(news) = news {
        phone.say(news).await?;
    }
    let welcome = wire::welcome(&shared.computer, &BUILD, shared.host(), address);
    phone.say(welcome).await?;

    let mut shown = shared.shown.subscribe();
    let mut told = Told::default();
    let mut stale = true;
    // The icon that asks to join, on this same phone.
    let mut joining = shared.joining.changes();
    joining.mark_changed();
    let mut asking = None;
    let mut next_update = time::Instant::now();
    let mut heard = time::Instant::now();
    let mut ping = time::interval(PING);
    // Dropped with the connection: nothing goes on for a phone that left.
    let mut questions = JoinSet::new();
    let mut orders = JoinSet::new();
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
                        let purpose = Purpose::Home(admitted.device.clone());
                        let (nonce, code) = another_way_in(&admitted.key, purpose, peer, shared)?;
                        phone.say(wire::home(&nonce, &code)).await?;
                    }
                    Some(Wanted::Move) => {
                        let purpose = Purpose::Name(admitted.device.clone());
                        let (nonce, code) = another_way_in(&admitted.key, purpose, peer, shared)?;
                        phone.say(wire::moving(&nonce, &code)).await?;
                    }
                    Some(Wanted::Forget) => {
                        shared.devices.remove(&admitted.device);
                    }
                    Some(Wanted::Join { id, yes }) => {
                        let now = Instant::now();
                        shared.joining.settle(peer, &id, &admitted.device, yes, now);
                    }
                    Some(Wanted::Party(id, on)) => {
                        // Without an account, there is nothing to add.
                        let may = !on || shared.shown.borrow().state.signed_in;
                        let done = may && (!on || shared.start_party());
                        if !on {
                            shared.end_party();
                        }
                        orders.spawn(async move { (id, done) });
                    }
                    Some(Wanted::PartyCode) => {
                        let code = party_code(&admitted.key, address, shared)?;
                        phone.say(code).await?;
                    }
                    Some(Wanted::SendAway(id, guest)) => {
                        let done = shared.send_away(&guest);
                        orders.spawn(async move { (id, done) });
                    }
                    Some(Wanted::Command(command)) => {
                        shared.ask(Request::Command(command));
                    }
                    Some(Wanted::Order(id, _)) if orders.len() >= ORDERS => {
                        phone.say(wire::done(id, false)).await?;
                    }
                    Some(Wanted::Order(id, command)) => {
                        let (reply, done) = oneshot::channel();
                        shared.ask(Request::Order { command, reply });
                        orders.spawn(async move {
                            let done = timeout(PATIENCE, done).await;
                            (id, matches!(done, Ok(Ok(true))))
                        });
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
            Some(ordered) = orders.join_next() => {
                let (id, done) = ordered.map_err(|_| Over)?;
                // What it changed comes first: the phone then forgets what it showed meanwhile.
                stale = false;
                let update = told.update(&shown.borrow_and_update(), Instant::now());
                if let Some(update) = update {
                    phone.say(update).await?;
                    next_update = time::Instant::now() + PACE;
                }
                phone.say(wire::done(id, done)).await?;
            }
            changed = joining.changed() => {
                changed.map_err(|_| Over)?;
                let question = shared.joining.question(peer, Instant::now());
                if question != asking {
                    let news = match &question {
                        Some((id, key)) => {
                            let nonce = crypto::random().map_err(|_| Over)?;
                            let number = crypto::hide(&crypto::number(key), &admitted.key, &nonce);
                            wire::join(id, &crypto::hex(&nonce), &number)
                        }
                        None => wire::NO_JOIN.into(),
                    };
                    phone.say(news).await?;
                    asking = question;
                }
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

/// A code for who holds `key`, at the address `peer`, that they alone can read, and the nonce it
/// is hidden with.
fn another_way_in(
    key: &Bytes32,
    purpose: Purpose,
    peer: IpAddr,
    shared: &Shared,
) -> Result<(String, String), Over> {
    let code = shared.devices.invite_again(purpose, peer, Instant::now());
    let nonce = crypto::random().map_err(|_| Over)?;
    let code = crypto::hide(&code.map_err(|_| Over)?, key, &nonce);
    Ok((crypto::hex(&nonce), code))
}

/// The QR code of the party, that who holds `key` alone can read. It leads to `address`, where the
/// phone that shows it reached us: its guests are on the same network.
fn party_code(key: &Bytes32, address: SocketAddr, shared: &Shared) -> Result<String, Over> {
    let Some((number, code)) = shared.parties.code() else {
        return Ok(wire::NO_PARTY_CODE.into());
    };
    let url = net::party_url(net::host(address.ip(), address.port()), &code);
    let drawn = qrcode::QrCode::new(&url).map_err(|_| Over)?;
    let size = drawn.width();
    let squares = drawn.into_colors();
    let byte = |squares: &[qrcode::Color]| {
        let bits = squares.iter().enumerate();
        bits.fold(0, |byte, (n, square)| {
            byte | (u8::from(*square == qrcode::Color::Dark) << (7 - n))
        })
    };
    let modules: Vec<u8> = squares.chunks(8).map(byte).collect();
    let nonce = crypto::random().map_err(|_| Over)?;
    let modules = crypto::hide_bytes(&modules, key, &nonce);
    let nonce = crypto::hex(&nonce);
    Ok(wire::party_code(number, &nonce, size, &modules))
}

/// What the app answers to a guest.
enum Reply {
    Found(Option<Vec<Track>>),
    Added(Added),
    TakenBack(bool),
}

/// Until the guest leaves, is sent away, or the party ends. All that they may do is here.
async fn entertain<S: AsyncRead + AsyncWrite + Unpin>(
    phone: &mut Phone<S>,
    mut entered: Entered,
    peer: IpAddr,
    news: Option<String>,
    shared: &Shared,
) -> Result<(), Over> {
    if let Some(news) = news {
        phone.say(news).await?;
    }
    let mut shown = shared.shown.subscribe();
    let mut told = GuestTold::default();
    let mut stale = true;
    let mut next_update = time::Instant::now();
    let mut heard = time::Instant::now();
    let mut ping = time::interval(PING);
    let mut replies = JoinSet::new();
    let guest = entered.guest.clone();
    loop {
        tokio::select! {
            // First of all: once the party is over, nothing more is read nor said.
            biased;
            why = &mut entered.leaving => {
                let why = match why {
                    Ok(Leave::SentAway) => wire::SENT_AWAY,
                    Ok(Leave::Replaced) => wire::REPLACED,
                    Err(_) => wire::OVER,
                };
                phone.say(why).await?;
                return Err(Over);
            }
            () = time::sleep_until(heard + SILENCE) => return Err(Over),
            message = phone.next() => {
                heard = time::Instant::now();
                let Some(text) = message? else { continue };
                let (now, parties) = (Instant::now(), &shared.parties);
                let room = replies.len() < GUEST_QUESTIONS;
                match wire::read_guest(&text) {
                    None => phone.say(wire::DENIED).await?,
                    Some(GuestWants::Pong) => phone.say(wire::PONG).await?,
                    Some(GuestWants::Search(id, text)) => {
                        if !room || !parties.may_search(&guest, peer, now) {
                            phone.say(wire::slow_down(id)).await?;
                            continue;
                        }
                        let (reply, found) = oneshot::channel();
                        shared.ask(Request::Guest(GuestRequest::Search { text, reply }));
                        replies.spawn(async move {
                            let found = timeout(PATIENCE, found).await;
                            (id, Reply::Found(found.ok().and_then(Result::ok).flatten()))
                        });
                    }
                    Some(GuestWants::Add(id, track)) => {
                        if !room || !parties.may_change(&guest, peer, now) {
                            phone.say(wire::slow_down(id)).await?;
                            continue;
                        }
                        let (reply, added) = oneshot::channel();
                        let guest = guest.clone();
                        shared.ask(Request::Guest(GuestRequest::Add { guest, track, reply }));
                        replies.spawn(async move {
                            let added = timeout(PATIENCE, added).await;
                            let added = added.ok().and_then(Result::ok);
                            (id, Reply::Added(added.unwrap_or(Added::Failed)))
                        });
                    }
                    Some(GuestWants::TakeBack(id, track)) => {
                        if !room || !parties.may_change(&guest, peer, now) {
                            phone.say(wire::slow_down(id)).await?;
                            continue;
                        }
                        let (reply, done) = oneshot::channel();
                        let guest = guest.clone();
                        shared.ask(Request::Guest(GuestRequest::TakeBack { guest, track, reply }));
                        replies.spawn(async move {
                            let done = timeout(PATIENCE, done).await;
                            (id, Reply::TakenBack(matches!(done, Ok(Ok(true)))))
                        });
                    }
                }
            }
            Some(reply) = replies.join_next() => {
                let (id, reply) = reply.map_err(|_| Over)?;
                // What it changed comes first, as for a phone.
                stale = false;
                let update = {
                    let shown = shown.borrow_and_update();
                    told.update(&shown, &guest, Instant::now())
                };
                if let Some(update) = update {
                    phone.say(update).await?;
                    next_update = time::Instant::now() + PACE;
                }
                phone.say(match reply {
                    Reply::Found(tracks) => wire::guest_found(id, tracks.as_deref()),
                    Reply::Added(added) => wire::guest_added(id, added),
                    Reply::TakenBack(done) => wire::done(id, done),
                }).await?;
            }
            changed = shown.changed(), if !stale => {
                changed.map_err(|_| Over)?;
                stale = true;
            }
            () = time::sleep_until(next_update), if stale => {
                stale = false;
                let update = {
                    let shown = shown.borrow_and_update();
                    told.update(&shown, &guest, Instant::now())
                };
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
        let here = ([127, 0, 0, 1], 80).into();
        let serving = run(server, [127, 0, 0, 1].into(), here, "", Arc::new(shared));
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
