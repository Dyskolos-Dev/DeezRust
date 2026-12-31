//! DeezRust controlled from a phone (dz-remote): the server follows the settings, the phone is
//! told what plays, and what it asks for is done as if it was asked here, every value checked
//! again. The dialog is [`crate::ui::pairing`], the settings `pages/settings/phone.rs`.
//!
//! The URL of an invitation lets a phone in: it is shown, never logged.
pub mod party;

use super::*;
use crate::backend::{is_episode, Fut};
use crate::pages::settings::SettingsMsg;
use dz_core::settings::Remote as RemoteSettings;
use dz_core::{Episode, Item};
use dz_remote::{
    Added, Address, Answer, Command, Config, Device, GuestRequest, Pairing, Place, Query, Repeat,
    Request, Server, Source, StartError, State,
};
use iced::futures::future::BoxFuture;
use iced::futures::stream;
use iced::widget::qr_code;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;
use tokio::sync::{mpsc, oneshot};

/// Without a server for want of a port or a network, one is tried again this often.
const RETRY: Duration = Duration::from_secs(15);
/// The clock of the pairing dialog.
const CLOCK: Duration = Duration::from_secs(1);
/// The dialog looks for another network this often.
const LOOK_AGAIN: Duration = Duration::from_secs(3);
/// How long the dialog says that a phone is paired, before it closes.
const SUCCESS: Duration = Duration::from_secs(3);
/// A new code comes a little before the old one stops working: a scan takes a moment.
const MARGIN: Duration = Duration::from_secs(3);
const LONGEST_SEARCH: usize = 200;
/// For the player to tell the queue after it was changed: past it, what waits goes on.
const SETTLING: Duration = Duration::from_secs(1);
/// The tracks given to phones that are remembered.
const GIVEN: usize = 20_000;

/// What the app needs of a [`Server`]; the tests have one of their own, which opens no port.
pub trait Link: Send {
    fn publish(&self, state: State);
    fn addresses(&self) -> Vec<Address>;
    fn invite(&self, address: Option<&Address>) -> Result<Pairing, StartError>;
    fn cancel_invitation(&self);
    fn devices(&self) -> Vec<Device>;
    fn remove(&self, id: &str);
    fn set_language(&self, language: dz_remote::Language);
    /// False when it cannot be started.
    fn start_party(&self) -> bool;
    fn end_party(&self);
    /// Where the QR code of the guests leads; None without a party.
    fn party_url(&self, address: &Address) -> Option<String>;
    fn send_away(&self, guest: &str);
}

impl Link for Server {
    fn publish(&self, state: State) {
        Server::publish(self, state);
    }
    fn addresses(&self) -> Vec<Address> {
        Server::addresses(self)
    }
    fn invite(&self, address: Option<&Address>) -> Result<Pairing, StartError> {
        Server::invite(self, address)
    }
    fn cancel_invitation(&self) {
        Server::cancel_invitation(self);
    }
    fn devices(&self) -> Vec<Device> {
        Server::devices(self)
    }
    fn remove(&self, id: &str) {
        Server::remove(self, id);
    }
    fn set_language(&self, language: dz_remote::Language) {
        Server::set_language(self, language);
    }
    fn start_party(&self) -> bool {
        Server::start_party(self)
    }
    fn end_party(&self) {
        Server::end_party(self);
    }
    fn party_url(&self, address: &Address) -> Option<String> {
        Server::party_url(self, address)
    }
    fn send_away(&self, guest: &str) {
        Server::send_away(self, guest);
    }
}

/// A server that listens, and what the phones ask it.
pub type Started = Result<(Box<dyn Link>, mpsc::UnboundedReceiver<Request>), StartError>;
/// Starts a server.
pub type Start = Arc<dyn Fn(Config) -> BoxFuture<'static, Started>>;

fn listen(config: Config) -> BoxFuture<'static, Started> {
    Box::pin(async move {
        let (mut server, requests) = Server::start(config).await?;
        // The phones stay paired when the router gives this computer another address.
        server.answer_to_name();
        Ok((Box::new(server) as Box<dyn Link>, requests))
    })
}

/// Something that is taken once, in a [`Message`], which must be `Clone`.
pub struct Slot<T>(Arc<Mutex<Option<T>>>);

impl<T> Slot<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(Some(value))))
    }

    pub fn take(&self) -> Option<T> {
        self.0.lock().ok()?.take()
    }
}

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::fmt::Debug for Slot<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Slot")
    }
}

type Reply = Slot<oneshot::Sender<Answer>>;
/// Tells a phone whether its order was done.
type Done = oneshot::Sender<bool>;
/// The tracks a guest found; None when it failed.
type GuestReply = Slot<oneshot::Sender<Option<Vec<Track>>>>;

/// Something that goes by the queue.
enum Order {
    Phone(Command, Option<Done>),
    /// Never a search.
    Guest(GuestRequest),
    /// This guest was sent away: their tracks go.
    Clear(String),
}

/// Who waits for an answer, and what it is.
enum Answered {
    Done(Done, bool),
    Added(oneshot::Sender<Added>, Added),
}

impl Answered {
    fn send(self) {
        // They may have left.
        match self {
            Answered::Done(reply, done) => drop(reply.send(done)),
            Answered::Added(reply, added) => drop(reply.send(added)),
        }
    }
}

/// The orders of the phones that go by the queue. The player changes it a moment after it is
/// asked to, and only then tells how it is: an order that comes in between would be checked
/// against a queue that is no more. It waits, whoever asked for the change.
#[derive(Default)]
struct Orders {
    /// How many times the player was asked to change the queue, and has not told it since.
    asked: usize,
    waiting: VecDeque<Order>,
    /// To answer once the queue is told, then once it is published.
    done: Vec<Answered>,
    ready: Vec<Answered>,
    /// Counts the times it settled.
    turn: u64,
}

impl Orders {
    fn settled(&mut self) {
        self.asked = 0;
        self.turn += 1;
        self.ready.append(&mut self.done);
    }

    fn give_up_if_waiting(&self) -> Task<Message> {
        if self.waiting.is_empty() {
            Task::none()
        } else {
            self.give_up_later()
        }
    }

    fn give_up_later(&self) -> Task<Message> {
        let turn = self.turn;
        Task::perform(tokio::time::sleep(SETTLING), move |()| {
            Message::Remote(RemoteMsg::GiveUp(turn))
        })
    }

    /// Answers `reply` once the phones can see it.
    fn answer(&mut self, reply: Option<Done>, done: bool) -> Task<Message> {
        let Some(reply) = reply else {
            return Task::none();
        };
        if self.asked == 0 {
            self.ready.push(Answered::Done(reply, done));
            return Task::none();
        }
        self.done.push(Answered::Done(reply, done));
        self.give_up_later()
    }
}

/// Goes by how the queue is numbered, or changes it: these keep their order.
fn by_queue(command: &Command) -> bool {
    matches!(
        command,
        Command::JumpTo { .. }
            | Command::RemoveFromQueue { .. }
            | Command::MoveInQueue { .. }
            | Command::ClearUpcoming { .. }
            | Command::PlayNext(_)
            | Command::Enqueue(_)
    )
}

/// The user's own playlists, albums and artists, just loaded.
#[derive(Debug, Clone)]
pub struct Lists {
    playlists: BackendResult<Vec<Playlist>>,
    albums: BackendResult<Vec<Album>>,
    artists: BackendResult<Vec<Artist>>,
}

#[derive(Debug, Clone)]
pub enum RemoteMsg {
    /// Opens the dialog that pairs a phone, or offers to turn the remote on.
    Open,
    /// Its section of the settings.
    Settings,
    /// Starts the server again after a problem; `true` when the user asks for it.
    Retry(bool),
    /// The start of this generation is over.
    Started(u64, Slot<Started>),
    /// From the server of this generation.
    Request(u64, Slot<Request>),
    /// The clock of the dialog.
    Tick(Instant),
    /// The address of this computer the QR code leads to.
    PickAddress(Address),
    /// Forgets a phone.
    Remove(String),
    /// The port field of the settings.
    PortInput(String),
    SubmitPort,

    // What a phone asked for was loaded.
    Found(Reply, Box<BackendResult<SearchResults>>),
    Lists(Reply, Box<Lists>),
    Downloaded(Reply, BackendResult<OfflineLibrary>),
    Tracks(Reply, Source, BackendResult<Vec<Track>>),
    PlayFavourites(BackendResult<Vec<Track>>),
    /// From this track on.
    PlayAt(Source, Id, BackendResult<Vec<Track>>),
    /// To add to the queue: next, or at its end.
    AddAll(Option<Slot<Done>>, bool, BackendResult<Vec<Track>>),
    /// The player did not tell the queue since this turn.
    GiveUp(u64),

    // The party.
    /// Opens the dialog on this, or shows it there.
    Show(party::View),
    StartParty,
    /// Asks whether to end the party, or not any more.
    AskEnd(bool),
    EndParty,
    /// Sends a guest away, for the whole party.
    SendAway(String),
    /// What a guest of the party of this number searched for.
    GuestFound(u64, GuestReply, Box<BackendResult<SearchResults>>),
}

/// Why no phone can connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    PortTaken(u16),
    NoNetwork,
    Other(String),
}

impl Problem {
    /// What is wrong, and what to do about it.
    pub fn texts(&self, i18n: I18n) -> (String, &'static str) {
        match self {
            Problem::PortTaken(port) => (
                i18n.tf("remote.port_taken", &[("port", &port.to_string())]),
                i18n.t("remote.port_taken_help"),
            ),
            Problem::NoNetwork => (
                i18n.t("remote.no_network").to_owned(),
                i18n.t("remote.no_network_help"),
            ),
            Problem::Other(error) => (
                i18n.tf("remote.failed", &[("error", error)]),
                i18n.t("remote.failed_help"),
            ),
        }
    }
}

impl From<StartError> for Problem {
    fn from(error: StartError) -> Self {
        match error {
            StartError::PortTaken(port) => Problem::PortTaken(port),
            StartError::NoNetwork => Problem::NoNetwork,
            StartError::Io(e) => Problem::Other(e.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Off,
    Starting,
    On,
    Failed(Problem),
}

/// What the QR code shown says.
pub struct Invitation {
    pub url: String,
    pub expires_at: Instant,
    /// `None` when it cannot be drawn: there is still the URL.
    pub code: Option<qr_code::Data>,
}

/// The dialog, while a phone is being paired.
pub struct Invite {
    pub addresses: Vec<Address>,
    /// The one the QR code leads to.
    pub address: Option<Address>,
    /// It is the user's choice.
    picked: bool,
    /// Or why there is none.
    pub invitation: Result<Invitation, Problem>,
    /// The phones paired before, by id and date.
    known: HashSet<(String, u64)>,
    pub now: Instant,
    looked: Instant,
    /// The name of the phone just paired, and when.
    pub paired: Option<(String, Instant)>,
}

/// What the phones ask, as a subscription.
#[derive(Clone)]
struct Requests {
    generation: u64,
    receiver: Slot<mpsc::UnboundedReceiver<Request>>,
}

impl Hash for Requests {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.generation.hash(state);
    }
}

impl Requests {
    fn stream(&self) -> impl stream::Stream<Item = Message> {
        let generation = self.generation;
        stream::unfold(self.receiver.take(), move |receiver| async move {
            let mut receiver = receiver?;
            let request = receiver.recv().await?;
            let message = RemoteMsg::Request(generation, Slot::new(request));
            Some((Message::Remote(message), Some(receiver)))
        })
    }
}

/// What phones were given, and may ask to play.
#[derive(Default)]
struct Given {
    tracks: HashMap<Id, Track>,
    albums: HashSet<Id>,
    playlists: HashSet<Id>,
    artists: HashSet<Id>,
}

impl Given {
    fn add_tracks(&mut self, tracks: &[Track]) {
        if self.tracks.len() + tracks.len() > GIVEN {
            self.tracks.clear();
        }
        self.tracks.extend(tracks.iter().map(|t| (t.id, t.clone())));
    }

    fn add(&mut self, item: &Item) {
        match item {
            Item::Track(t) => self.add_tracks(std::slice::from_ref(t)),
            Item::Album(a) => {
                self.albums.insert(a.id);
            }
            Item::Artist(a) => {
                self.artists.insert(a.id);
            }
            Item::Playlist(p) => {
                self.playlists.insert(p.id);
            }
            Item::Podcast(_) | Item::Episode(_) | Item::Mix(_) => {}
        }
    }
}

/// The remote as the app holds it.
pub struct Remote {
    pub status: Status,
    /// The paired phones, while the server is there.
    pub devices: Vec<Device>,
    pub invite: Option<Invite>,
    pub port_input: String,
    /// What was asked as a port is not one: the settings say so.
    pub port_wrong: bool,
    start: Start,
    link: Option<Box<dyn Link>>,
    requests: Option<Requests>,
    /// Counts the starts and stops: what comes from an older server is dropped.
    generation: u64,
    given: Given,
    published: Option<State>,
    /// The queue as the phones get it, made again once it changed.
    queue: Option<Arc<Vec<Track>>>,
    /// The shuffle a phone just asked for, until the player tells it is so: a list started right
    /// after must not undo it.
    shuffle: Option<bool>,
    orders: Orders,
    pub hosting: party::Hosting,
}

impl Remote {
    pub fn new(settings: &RemoteSettings) -> Self {
        Self {
            status: Status::Off,
            devices: Vec::new(),
            invite: None,
            port_input: settings.port.to_string(),
            port_wrong: false,
            start: Arc::new(listen),
            link: None,
            requests: None,
            generation: 0,
            given: Given::default(),
            published: None,
            queue: None,
            shuffle: None,
            orders: Orders::default(),
            hosting: party::Hosting::default(),
        }
    }

    /// Starts its servers with `start`.
    #[cfg(test)]
    pub fn start_with(&mut self, start: Start) {
        self.start = start;
    }

    /// Closes every connection and the port.
    pub fn stop(&mut self) {
        self.generation += 1;
        self.link = None;
        self.requests = None;
        self.devices.clear();
        self.invite = None;
        self.published = None;
        self.orders.waiting.clear();
        self.hosting = party::Hosting::default();
        self.status = Status::Off;
    }

    /// A phone is connected now.
    pub fn connected(&self) -> bool {
        self.devices.iter().any(|d| d.connected)
    }

    /// The queue is not the same any more.
    pub fn queue_changed(&mut self) {
        self.queue = None;
    }

    /// The player is asked for `command`, by a phone or here.
    pub fn player_asked(&mut self, command: &PlayerCommand, playback: &Playback) {
        self.hosting.player_asked(command, playback);
        let total = playback.queue.len();
        let changes = match command {
            PlayerCommand::Enqueue(tracks) | PlayerCommand::PlayNext(tracks) => !tracks.is_empty(),
            PlayerCommand::JumpTo(index) | PlayerCommand::RemoveFromQueue(index) => *index < total,
            PlayerCommand::MoveInQueue { from, to } => from != to && *from.max(to) < total,
            PlayerCommand::ClearUpcoming => playback.index.map_or(0, |i| i + 1) < total,
            PlayerCommand::Play { .. } | PlayerCommand::SetShuffle(_) => true,
            _ => false,
        };
        self.orders.asked += usize::from(changes);
    }

    /// The player told its shuffle.
    pub fn shuffle_told(&mut self) {
        self.shuffle = None;
    }

    /// Forgets what the account gave.
    pub fn signed_out(&mut self) {
        self.given = Given::default();
        self.orders.waiting.clear();
        // The guests add to what this account plays.
        self.hosting = party::Hosting::default();
        if let Some(link) = &self.link {
            link.end_party();
        }
    }

    /// The port typed in the settings, when it is one.
    pub fn typed_port(&self) -> Option<u16> {
        let port = self.port_input.trim().parse().ok()?;
        RemoteSettings::PORTS.contains(&port).then_some(port)
    }

    pub fn subscriptions(&self, dialog: bool) -> Vec<Subscription<Message>> {
        let mut subs = Vec::new();
        if let Some(requests) = &self.requests {
            subs.push(Subscription::run_with(requests.clone(), Requests::stream));
        }
        if dialog {
            subs.push(time::every(CLOCK).map(|now| Message::Remote(RemoteMsg::Tick(now))));
        }
        if matches!(self.status, Status::Failed(_)) {
            subs.push(time::every(RETRY).map(|_| Message::Remote(RemoteMsg::Retry(false))));
        }
        subs
    }

    fn failed(&mut self, problem: Problem) {
        let status = Status::Failed(problem);
        if self.status != status {
            tracing::warn!("no phone can connect: {status:?}");
        }
        self.status = status;
    }

    /// A code for `address`, or for the likeliest one; the previous code stops working.
    fn invite_at(&mut self, address: Option<Address>, picked: bool, now: Instant) {
        let Some(link) = &self.link else {
            return;
        };
        let addresses = link.addresses();
        let address = address.or_else(|| addresses.first().cloned());
        let invitation = link
            .invite(address.as_ref())
            .map(|pairing| Invitation {
                code: qr_code::Data::new(&pairing.url).ok(),
                url: pairing.url,
                expires_at: pairing.expires_at,
            })
            .map_err(Problem::from);
        let known = match self.invite.take() {
            Some(invite) => invite.known,
            None => known(&link.devices()),
        };
        self.invite = Some(Invite {
            addresses,
            address,
            picked,
            invitation,
            known,
            now,
            looked: now,
            paired: None,
        });
    }

    /// The dialog's clock: a new code before this one expires, or when the network is no longer
    /// the same. Returns whether the dialog is over.
    fn tick(&mut self, now: Instant) -> bool {
        let (Some(link), Some(invite)) = (&self.link, &mut self.invite) else {
            return false;
        };
        invite.now = invite.now.max(now);
        if let Some((_, since)) = &invite.paired {
            return now.saturating_duration_since(*since) >= SUCCESS;
        }
        let expired = match &invite.invitation {
            Ok(invitation) => now + MARGIN >= invitation.expires_at,
            Err(_) => true,
        };
        let mut moved = false;
        if expired || now.saturating_duration_since(invite.looked) >= LOOK_AGAIN {
            invite.looked = now;
            let addresses = link.addresses();
            let gone = !invite
                .address
                .as_ref()
                .is_some_and(|a| addresses.contains(a));
            // Without a choice, the likeliest address: it may be another one now.
            let better = !invite.picked && addresses.first() != invite.address.as_ref();
            moved = gone || better;
            if gone {
                invite.picked = false;
            }
            invite.addresses = addresses;
        }
        if expired || moved {
            let address = invite.address.clone().filter(|_| !moved);
            let picked = invite.picked;
            self.invite_at(address, picked, now);
        }
        false
    }

    fn on_devices(&mut self, devices: Vec<Device>) {
        self.devices = devices;
        let Some(invite) = self.invite.as_mut().filter(|i| i.paired.is_none()) else {
            return;
        };
        let new = |d: &&Device| !invite.known.contains(&(d.id.clone(), d.paired_at));
        if let Some(device) = self.devices.iter().find(new) {
            invite.paired = Some((device.name.clone(), Instant::now()));
        }
    }
}

fn known(devices: &[Device]) -> HashSet<(String, u64)> {
    let phones = devices.iter().map(|d| (d.id.clone(), d.paired_at));
    phones.collect()
}

/// The same for the phone, the queue being the same one or not.
fn same(a: &State, b: &State) -> bool {
    let State {
        track,
        favourite,
        playing,
        position_ms,
        duration_ms,
        volume,
        muted,
        shuffle,
        repeat,
        queue,
        index,
        accent,
        signed_in,
        online,
        asked,
    } = a;
    Arc::ptr_eq(queue, &b.queue)
        && (position_ms, duration_ms, volume) == (&b.position_ms, &b.duration_ms, &b.volume)
        && (favourite, playing, muted) == (&b.favourite, &b.playing, &b.muted)
        && (shuffle, repeat, index) == (&b.shuffle, &b.repeat, &b.index)
        && (signed_in, online, accent) == (&b.signed_in, &b.online, &b.accent)
        && *asked == b.asked
        && *track == b.track
}

/// Nothing of the Deezer session goes to the server: neither the tokens of the tracks nor, for
/// the episodes, the address of their stream, which takes the same place.
fn bare(track: &Track) -> Track {
    Track {
        track_token: None,
        ..track.clone()
    }
}

fn bare_all(tracks: &[Track]) -> Vec<Track> {
    tracks.iter().map(bare).collect()
}

/// A card: its tracks are asked for apart.
fn album_card(album: Album) -> Album {
    Album {
        tracks: Vec::new(),
        ..album
    }
}

fn artist_card(artist: Artist) -> Artist {
    Artist {
        top_tracks: Vec::new(),
        albums: Vec::new(),
        ..artist
    }
}

fn playlist_card(playlist: Playlist) -> Playlist {
    Playlist {
        tracks: Vec::new(),
        ..playlist
    }
}

fn item_card(item: Item) -> Item {
    match item {
        Item::Track(t) => Item::Track(bare(&t)),
        Item::Album(a) => Item::Album(album_card(a)),
        Item::Artist(a) => Item::Artist(artist_card(a)),
        Item::Playlist(p) => Item::Playlist(playlist_card(p)),
        Item::Podcast(p) => Item::Podcast(podcast_card(p)),
        Item::Episode(e) => Item::Episode(Episode {
            stream_url: None,
            ..e
        }),
        Item::Mix(m) => Item::Mix(m),
    }
}

fn podcast_card(podcast: Podcast) -> Podcast {
    Podcast {
        episodes: Vec::new(),
        ..podcast
    }
}

/// `items` in the order `by`.
fn arranged<T: Sortable + Clone>(items: &[T], by: dz_core::settings::SortOrder) -> Vec<T> {
    let order = sort::order(items, by, "");
    order.into_iter().map(|i| items[i].clone()).collect()
}

fn give(reply: &Reply, answer: Answer) {
    if let Some(reply) = reply.take() {
        // The phone may have left.
        let _ = reply.send(answer);
    }
}

fn language(lang: Lang) -> dz_remote::Language {
    match lang {
        Lang::Fr => dz_remote::Language::French,
        Lang::En => dz_remote::Language::English,
    }
}

/// The name of this computer.
fn computer() -> String {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(not(windows))]
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
    let name = name.map(|n| n.trim().to_owned());
    name.filter(|n| !n.is_empty())
        .unwrap_or_else(|| "DeezRust".into())
}

impl App {
    /// Makes the server follow the settings: started, stopped, or on another port.
    pub(super) fn apply_remote(&mut self) -> Task<Message> {
        self.remote.stop();
        self.remote.port_input = self.settings.remote.port.to_string();
        self.remote.port_wrong = false;
        if !self.settings.remote.enabled {
            return Task::none();
        }
        self.remote.status = Status::Starting;
        self.start_remote()
    }

    fn start_remote(&mut self) -> Task<Message> {
        self.remote.generation += 1;
        let generation = self.remote.generation;
        let config = Config {
            port: self.settings.remote.port,
            devices_file: dz_core::paths::config_dir().join("paired-phones.json"),
            computer: computer(),
            language: language(self.i18n.lang),
        };
        Task::perform((self.remote.start)(config), move |started| {
            Message::Remote(RemoteMsg::Started(generation, Slot::new(started)))
        })
    }

    pub(super) fn on_remote(&mut self, msg: RemoteMsg) -> Task<Message> {
        match msg {
            RemoteMsg::Open => {
                // During a party, the code on this screen is the one of the guests.
                let party = self.remote.hosting.party.is_some();
                self.show_party(if party {
                    party::View::Party
                } else {
                    party::View::Pair
                })
            }
            RemoteMsg::Show(view) => self.show_party(view),
            RemoteMsg::StartParty => self.start_party(),
            RemoteMsg::AskEnd(ending) => {
                self.remote.hosting.ending = ending;
                Task::none()
            }
            RemoteMsg::EndParty => self.end_party(),
            RemoteMsg::SendAway(guest) => {
                if let Some(link) = &self.remote.link {
                    link.send_away(&guest);
                }
                Task::none()
            }
            RemoteMsg::GuestFound(party, reply, found) => {
                self.guest_found(party, &reply, *found);
                Task::none()
            }
            RemoteMsg::Settings => {
                self.dialog = None;
                self.settings_section = SettingsSection::Phone;
                self.update(Message::Navigate(Route::Settings))
            }
            RemoteMsg::Retry(asked) => {
                if !matches!(self.remote.status, Status::Failed(_)) {
                    return Task::none();
                }
                if asked {
                    self.remote.status = Status::Starting;
                }
                self.start_remote()
            }
            RemoteMsg::Started(generation, started) => {
                // Stopped meanwhile: letting it go closes it.
                let started = started.take();
                if generation != self.remote.generation {
                    return Task::none();
                }
                match started {
                    Some(Ok((link, receiver))) => {
                        link.set_language(language(self.i18n.lang));
                        let remote = &mut self.remote;
                        remote.devices = link.devices();
                        remote.link = Some(link);
                        remote.published = None;
                        remote.requests = Some(Requests {
                            generation,
                            receiver: Slot::new(receiver),
                        });
                        remote.status = Status::On;
                    }
                    Some(Err(e)) => self.remote.failed(e.into()),
                    None => {}
                }
                Task::none()
            }
            RemoteMsg::Request(generation, request) => match request.take() {
                Some(request) if generation == self.remote.generation => self.on_request(request),
                _ => Task::none(),
            },
            RemoteMsg::Tick(now) => {
                self.remote.tick_poster(now);
                if self.remote.tick(now) && matches!(self.dialog, Some(Dialog::Phone)) {
                    self.dialog = None;
                }
                Task::none()
            }
            RemoteMsg::PickAddress(address) => {
                if self.remote.hosting.view == party::View::Pair {
                    self.remote.invite_at(Some(address), true, Instant::now());
                } else {
                    self.remote.pick_party_address(address);
                }
                Task::none()
            }
            RemoteMsg::Remove(id) => {
                if let Some(link) = &self.remote.link {
                    link.remove(&id);
                    self.remote.devices = link.devices();
                }
                Task::none()
            }
            RemoteMsg::PortInput(text) => {
                self.remote.port_input = text.chars().filter(char::is_ascii_digit).collect();
                self.remote.port_wrong = false;
                Task::none()
            }
            RemoteMsg::SubmitPort => match self.remote.typed_port() {
                Some(port) if port == self.settings.remote.port => Task::none(),
                Some(port) => self.update(Message::Settings(SettingsMsg::RemotePort(port))),
                None => {
                    self.remote.port_wrong = true;
                    Task::none()
                }
            },

            RemoteMsg::Found(reply, result) => {
                give(
                    &reply,
                    match *result {
                        Ok(found) => Answer::Search(self.found(found)),
                        Err(e) => Answer::Failed(e.text),
                    },
                );
                Task::none()
            }
            RemoteMsg::Lists(reply, lists) => {
                let Lists {
                    playlists,
                    albums,
                    artists,
                } = *lists;
                let failed = match (&playlists, &albums, &artists) {
                    (Err(e), Err(_), Err(_)) => Some(e.text.clone()),
                    _ => None,
                };
                let tasks = [
                    Loaded::Playlists(playlists),
                    Loaded::Albums(albums),
                    Loaded::Artists(artists),
                ]
                .map(|l| self.update(Message::Loaded(Box::new(l))));
                give(
                    &reply,
                    match failed {
                        Some(error) => Answer::Failed(error),
                        None => self.library_answer(),
                    },
                );
                Task::batch(tasks)
            }
            RemoteMsg::Downloaded(reply, result) => {
                let answer = match result {
                    Ok(library) => self.listed(&library.playlists, &library.albums, &[]),
                    Err(e) => Answer::Failed(e.text),
                };
                give(&reply, answer);
                Task::none()
            }
            RemoteMsg::Tracks(reply, source, result) => {
                give(
                    &reply,
                    match result {
                        Ok(tracks) => self.tracks_answer(&source, &tracks),
                        Err(e) => Answer::Failed(e.text),
                    },
                );
                Task::none()
            }
            RemoteMsg::PlayFavourites(tracks) => {
                let by = self.sort_order(SortList::Favourites);
                let tracks = tracks.map(|tracks| sort::sorted(tracks, by));
                self.play_favourites(tracks)
            }
            RemoteMsg::PlayAt(source, track, tracks) => self.play_at(&source, track, tracks),
            RemoteMsg::AddAll(reply, next, tracks) => {
                self.add(reply.and_then(|r| r.take()), next, tracks)
            }
            RemoteMsg::GiveUp(turn) if turn == self.remote.orders.turn => {
                let given_up = self.remote.hosting.give_up();
                self.remote.orders.done.extend(given_up);
                self.remote.orders.settled();
                self.run_waiting()
            }
            RemoteMsg::GiveUp(_) => Task::none(),
        }
    }

    /// After every message: tells the phones what changed, and has an invitation out exactly
    /// while its code is shown, whatever closed it.
    pub(super) fn sync_remote(&mut self) {
        let dialog = matches!(self.dialog, Some(Dialog::Phone));
        let shown = dialog && self.remote.hosting.view == party::View::Pair;
        self.remote.sync_poster(dialog && !shown);
        let Some(link) = &self.remote.link else {
            return;
        };
        if !shown && self.remote.invite.take().is_some() {
            link.cancel_invitation();
        }
        if shown && self.remote.invite.is_none() {
            self.remote.invite_at(None, false, Instant::now());
        }
        // A track of a guest is on its way: it is shown where it goes, not everywhere it was.
        if self.remote.hosting.busy() {
            return;
        }
        let state = self.remote_state();
        let remote = &mut self.remote;
        if !remote.published.as_ref().is_some_and(|p| same(p, &state)) {
            if let Some(link) = &remote.link {
                link.publish(state.clone());
                remote.published = Some(state);
            }
        }
        remote.orders.ready.drain(..).for_each(Answered::send);
    }

    /// What the phones show.
    fn remote_state(&mut self) -> State {
        let asked = self.remote.hosting.asked();
        let playback = &self.playback;
        let queue = self
            .remote
            .queue
            .get_or_insert_with(|| Arc::new(bare_all(&playback.queue)))
            .clone();
        let chosen = self.chosen_accent();
        let accent = if self.settings.appearance.dynamic_accent {
            // Not every colour of the way there: the phone fades by itself.
            self.dynamic_accent.target(self.preset(), chosen)
        } else {
            chosen
        };
        let track = playback.track.as_ref();
        State {
            track: track.map(bare),
            favourite: track.is_some_and(|t| self.favourite_ids.contains(&t.id)),
            playing: playback.playing,
            position_ms: playback.position_ms,
            duration_ms: playback.duration_ms,
            // Muted, the one that comes back.
            volume: playback.muted_from.unwrap_or(playback.volume),
            muted: playback.muted_from.is_some(),
            shuffle: playback.shuffle,
            repeat: match playback.repeat {
                RepeatMode::Off => Repeat::Off,
                RepeatMode::All => Repeat::All,
                RepeatMode::One => Repeat::One,
            },
            queue,
            index: playback.index,
            accent: theme::to_hex(accent),
            signed_in: matches!(self.session, Session::LoggedIn(_)),
            online: self.online,
            asked,
        }
    }

    pub(super) fn remote_language(&self) {
        if let Some(link) = &self.remote.link {
            link.set_language(language(self.i18n.lang));
        }
    }

    // ---- what the phones ask ----

    fn on_request(&mut self, request: Request) -> Task<Message> {
        match request {
            Request::Devices(devices) => {
                self.remote.on_devices(devices);
                Task::none()
            }
            Request::Party(party) => self.on_party(party),
            Request::Guest(request) => self.on_guest(request),
            Request::Command(command) if matches!(self.session, Session::LoggedIn(_)) => {
                self.on_order(command, None)
            }
            Request::Order { command, reply } if matches!(self.session, Session::LoggedIn(_)) => {
                self.on_order(command, Some(reply))
            }
            Request::Command(_) | Request::Order { .. } => Task::none(),
            Request::Query { query, reply } => {
                let reply = Slot::new(reply);
                if !matches!(self.session, Session::LoggedIn(_)) {
                    let text = self.i18n.t("account.signed_out").to_owned();
                    give(&reply, Answer::Failed(text));
                    return Task::none();
                }
                self.on_query(query, reply)
            }
        }
    }

    fn on_order(&mut self, command: Command, reply: Option<Done>) -> Task<Message> {
        let orders = &mut self.remote.orders;
        if by_queue(&command) && (orders.asked > 0 || !orders.waiting.is_empty()) {
            orders.waiting.push_back(Order::Phone(command, reply));
            return orders.give_up_later();
        }
        self.carry_out(command, reply)
    }

    fn carry_out(&mut self, command: Command, reply: Option<Done>) -> Task<Message> {
        if let Command::AddAll { source, next } = command {
            return self.add_all(source, next, reply);
        }
        let task = self.on_remote_command(command);
        let answer = self.remote.orders.answer(reply, task.is_some());
        Task::batch([task.unwrap_or_else(Task::none), answer])
    }

    /// The player told its queue: what waited for it goes on.
    pub(super) fn queue_told(&mut self) -> Task<Message> {
        let Remote {
            hosting, orders, ..
        } = &mut self.remote;
        if !hosting.queue_told(&self.playback, orders.asked <= 1) {
            return Task::none();
        }
        orders.asked = orders.asked.saturating_sub(1);
        if orders.asked == 0 {
            orders.settled();
        } else if hosting.upset() {
            // The guests' tracks do not wait for ever for an answer that got lost.
            let give_up = orders.give_up_later();
            return Task::batch([give_up, self.run_waiting()]);
        }
        self.run_waiting()
    }

    fn run_waiting(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        while self.remote.orders.asked == 0 {
            if let Some(task) = self.settle_guests() {
                tasks.push(task);
                continue;
            }
            let task = match self.remote.orders.waiting.pop_front() {
                Some(Order::Phone(command, reply)) => self.carry_out(command, reply),
                Some(Order::Guest(request)) => self.serve_guest(request),
                Some(Order::Clear(guest)) => self.clear_guest(guest),
                None => break,
            };
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    /// None when it is refused: out of date, unknown, or already so.
    fn on_remote_command(&mut self, command: Command) -> Option<Task<Message>> {
        let queued = |app: &App, index: usize, track: Id| {
            let there = app.playback.queue.get(index);
            there.is_some_and(|t| t.id == track)
        };
        let message = match command {
            Command::Play => Message::Desktop(DesktopEvent::Play),
            Command::Pause => Message::Desktop(DesktopEvent::Pause),
            Command::TogglePause => Message::Desktop(DesktopEvent::TogglePlayPause),
            Command::Next => Message::Desktop(DesktopEvent::Next),
            Command::Previous => Message::Desktop(DesktopEvent::Previous),
            Command::Seek(ms) => Message::Desktop(DesktopEvent::SeekTo(Duration::from_millis(ms))),
            Command::SetVolume(volume) if volume.is_finite() => Message::Volume(volume),
            Command::SetMuted(on) => {
                let muted = self.playback.muted_from.is_some();
                // At zero already, muting would make it audible.
                if on == muted || (on && self.playback.volume <= 0.001) {
                    return None;
                }
                Message::ToggleMute
            }
            // Even when it seems so already: what was asked just before may not have come back.
            Command::SetShuffle(on) => {
                self.remote.shuffle = Some(on);
                Message::Player(PlayerCommand::SetShuffle(on))
            }
            Command::SetRepeat(repeat) => Message::Player(PlayerCommand::SetRepeat(match repeat {
                Repeat::Off => RepeatMode::Off,
                Repeat::All => RepeatMode::All,
                Repeat::One => RepeatMode::One,
            })),
            Command::SetFavourite(id, on) if on != self.favourite_ids.contains(&id) => {
                match self.known_track(id) {
                    Some(track) if !is_episode(&track) => Message::ToggleFavourite(track),
                    _ => return None,
                }
            }
            Command::JumpTo { index, track } if queued(self, index, track) => {
                Message::PlayFrom(TrackSource::Queue, index)
            }
            Command::RemoveFromQueue { index, track } if queued(self, index, track) => {
                Message::Player(PlayerCommand::RemoveFromQueue(index))
            }
            Command::MoveInQueue { index, track, to }
                if queued(self, index, track) && self.playback.index != Some(index) =>
            {
                if matches!(to, Place::After { index, track } if !queued(self, index, track)) {
                    return None;
                }
                let playback = &self.playback;
                let to = to.index(index, playback.index, playback.queue.len());
                if to == index {
                    return Some(Task::none());
                }
                Message::Player(PlayerCommand::MoveInQueue { from: index, to })
            }
            Command::ClearUpcoming { playing, total }
                if total == self.playback.queue.len()
                    && playing.map(|(index, _)| index) == self.playback.index
                    && playing.is_none_or(|(index, track)| queued(self, index, track)) =>
            {
                Message::Player(PlayerCommand::ClearUpcoming)
            }
            Command::Start(source) => return Some(self.start_source(source)),
            Command::StartAt { source, track } => return Some(self.start_at(source, track)),
            Command::PlayNext(id) => {
                Message::Player(PlayerCommand::PlayNext(vec![self.known_track(id)?]))
            }
            Command::Enqueue(id) => {
                Message::Player(PlayerCommand::Enqueue(vec![self.known_track(id)?]))
            }
            // Out of date, or already so.
            Command::SetVolume(_)
            | Command::SetFavourite(..)
            | Command::JumpTo { .. }
            | Command::RemoveFromQueue { .. }
            | Command::MoveInQueue { .. }
            | Command::ClearUpcoming { .. } => return None,
            Command::AddAll { source, next } => return Some(self.add_all(source, next, None)),
        };
        Some(self.update(message))
    }

    /// Adds a whole list to the queue, in the order of its page. Not Flow: it has no end.
    fn add_all(&mut self, source: Source, next: bool, reply: Option<Done>) -> Task<Message> {
        if source == Source::Flow || !self.knows(&source) {
            return self.remote.orders.answer(reply, false);
        }
        if let Some(tracks) = self.loaded_tracks(&source) {
            return self.add(reply, next, Ok(tracks));
        }
        let Some(tracks) = self.load_tracks(&source) else {
            return self.remote.orders.answer(reply, false);
        };
        let reply = reply.map(Slot::new);
        Task::perform(tracks, move |r| {
            Message::Remote(RemoteMsg::AddAll(reply.clone(), next, r))
        })
    }

    fn add(
        &mut self,
        reply: Option<Done>,
        next: bool,
        tracks: BackendResult<Vec<Track>>,
    ) -> Task<Message> {
        // The phone tells that it failed.
        let tracks = tracks.unwrap_or_default();
        if tracks.is_empty() {
            return self.remote.orders.answer(reply, false);
        }
        let command = if next {
            PlayerCommand::PlayNext(tracks)
        } else {
            PlayerCommand::Enqueue(tracks)
        };
        let task = self.update(Message::Player(command));
        Task::batch([task, self.remote.orders.answer(reply, true)])
    }

    /// Whether a phone was given it, or may have been.
    fn knows(&self, source: &Source) -> bool {
        match *source {
            Source::Flow | Source::Favourites => true,
            Source::Track(id) => self.known_track(id).is_some(),
            Source::Album(id) => self.knows_album(id),
            Source::Playlist(id) => self.knows_playlist(id),
            Source::Artist(id) => self.knows_artist(id),
        }
    }

    /// As the phone asked, or as it is.
    fn remote_shuffle(&self) -> bool {
        self.remote.shuffle.unwrap_or(self.playback.shuffle)
    }

    /// Plays `source`; the shuffle stays as it is, which Flow does without.
    fn start_source(&mut self, source: Source) -> Task<Message> {
        let shuffle = source != Source::Flow && self.remote_shuffle();
        let collection = match source {
            Source::Flow => Collection::Mix(dz_deezer::mix::flow_mix().id),
            Source::Album(id) if self.knows_album(id) => Collection::Album(id),
            Source::Playlist(id) if self.knows_playlist(id) => Collection::Playlist(id),
            Source::Artist(id) if self.knows_artist(id) => Collection::Artist(id),
            Source::Track(id) => {
                return match self.known_track(id) {
                    Some(track) => self.update(Message::Player(PlayerCommand::Play {
                        tracks: vec![track],
                        start: 0,
                        mix: None,
                    })),
                    None => Task::none(),
                };
            }
            Source::Favourites => {
                return match self.favourites() {
                    Some(tracks) => self.play_favourites(Ok(tracks)),
                    None => Task::perform(self.backend.favourite_tracks(), |r| {
                        Message::Remote(RemoteMsg::PlayFavourites(r))
                    }),
                };
            }
            Source::Album(_) | Source::Playlist(_) | Source::Artist(_) => return Task::none(),
        };
        self.update(Message::PlayCollection(collection, shuffle))
    }

    /// Plays a list from one of its tracks, as a double click on its page does.
    fn start_at(&mut self, source: Source, track: Id) -> Task<Message> {
        if matches!(source, Source::Track(_)) {
            return self.start_source(source);
        }
        if !self.knows(&source) {
            return Task::none();
        }
        if let Some(tracks) = self.loaded_tracks(&source) {
            return self.play_at(&source, track, Ok(tracks));
        }
        let Some(tracks) = self.load_tracks(&source) else {
            return Task::none();
        };
        Task::perform(tracks, move |r| {
            Message::Remote(RemoteMsg::PlayAt(source.clone(), track, r))
        })
    }

    /// `track` may have left the list since the phone saw it: then from the start.
    fn play_at(
        &mut self,
        source: &Source,
        track: Id,
        tracks: BackendResult<Vec<Track>>,
    ) -> Task<Message> {
        let tracks = match tracks {
            Ok(tracks) if !tracks.is_empty() => tracks,
            Ok(_) => {
                self.toast(ToastKind::Info, self.i18n.t("toast.nothing_to_play"));
                return Task::none();
            }
            Err(e) => {
                self.error(e);
                return Task::none();
            }
        };
        let flow = dz_deezer::mix::flow_mix().id;
        let (name, mix) = match source {
            Source::Flow => {
                let name = crate::stats::collection_name(&Collection::Mix(flow.clone()));
                (name, Some(flow))
            }
            Source::Favourites => (crate::stats::source_name(&TrackSource::Favourites), None),
            Source::Album(id) => (crate::stats::source_name(&TrackSource::Album(*id)), None),
            Source::Playlist(id) => (crate::stats::source_name(&TrackSource::Playlist(*id)), None),
            Source::Artist(id) => (
                crate::stats::source_name(&TrackSource::ArtistTop(*id)),
                None,
            ),
            Source::Track(_) => (crate::stats::source_name(&TrackSource::Search), None),
        };
        self.playing_from(name);
        let start = tracks.iter().position(|t| t.id == track).unwrap_or(0);
        self.update(Message::Player(PlayerCommand::Play { tracks, start, mix }))
    }

    /// Plays the favourites; the shuffle stays as it is.
    fn play_favourites(&mut self, tracks: BackendResult<Vec<Track>>) -> Task<Message> {
        self.playing_from(crate::stats::source_name(&TrackSource::Favourites));
        self.update(Message::CollectionLoaded {
            tracks,
            shuffle: self.remote_shuffle(),
            mix: None,
        })
    }

    /// The favourites in the order of their page, whatever its filter hides.
    fn favourites(&self) -> Option<Vec<Track>> {
        let tracks = self.library.favourites.get()?;
        Some(arranged(tracks, self.sort_order(SortList::Favourites)))
    }

    /// A track the phone was shown: playing, queued, loved, or given in an answer.
    fn known_track(&self, id: Id) -> Option<Track> {
        let favourites = self.library.favourites.get().into_iter().flatten();
        let playing = self.playback.track.iter().chain(&self.playback.queue);
        let given = self.remote.given.tracks.get(&id);
        given
            .or_else(|| playing.chain(favourites).find(|t| t.id == id))
            .cloned()
    }

    fn knows_album(&self, id: Id) -> bool {
        self.remote.given.albums.contains(&id) || self.is_saved(&Collection::Album(id))
    }

    fn knows_playlist(&self, id: Id) -> bool {
        self.remote.given.playlists.contains(&id) || self.is_saved(&Collection::Playlist(id))
    }

    fn knows_artist(&self, id: Id) -> bool {
        self.remote.given.artists.contains(&id) || self.is_saved(&Collection::Artist(id))
    }

    fn on_query(&mut self, query: Query, reply: Reply) -> Task<Message> {
        match query {
            Query::Search(query) => {
                let query: String = query.trim().chars().take(LONGEST_SEARCH).collect();
                if query.is_empty() {
                    give(&reply, Answer::Search(SearchResults::default()));
                    return Task::none();
                }
                Task::perform(self.backend.search(query), move |r| {
                    Message::Remote(RemoteMsg::Found(reply.clone(), Box::new(r)))
                })
            }
            // Without the account, what can be listened to.
            Query::Library if self.account_pending => {
                Task::perform(self.backend.offline_library(), move |r| {
                    Message::Remote(RemoteMsg::Downloaded(reply.clone(), r))
                })
            }
            Query::Library => {
                let library = &self.library;
                let loaded = library.playlists.get().is_some()
                    && library.albums.get().is_some()
                    && library.artists.get().is_some();
                if loaded {
                    give(&reply, self.library_answer());
                    return Task::none();
                }
                let b = &self.backend;
                let lists = iced::futures::future::join3(
                    b.library_playlists(),
                    b.library_albums(),
                    b.library_artists(),
                );
                Task::perform(lists, move |(playlists, albums, artists)| {
                    let lists = Lists {
                        playlists,
                        albums,
                        artists,
                    };
                    Message::Remote(RemoteMsg::Lists(reply.clone(), Box::new(lists)))
                })
            }
            Query::Tracks(source) => {
                if let Some(tracks) = self.loaded_tracks(&source) {
                    let answer = self.tracks_answer(&source, &tracks);
                    give(&reply, answer);
                    return Task::none();
                }
                // Not one the phone was given.
                let Some(tracks) = self.load_tracks(&source) else {
                    let text = self.i18n.t("toast.nothing_to_play").to_owned();
                    give(&reply, Answer::Failed(text));
                    return Task::none();
                };
                Task::perform(tracks, move |r| {
                    Message::Remote(RemoteMsg::Tracks(reply.clone(), source.clone(), r))
                })
            }
        }
    }

    /// Loads the tracks of `source`, in the order of its page.
    fn load_tracks(&self, source: &Source) -> Option<Fut<Vec<Track>>> {
        let b = &self.backend;
        let sorted = |tracks: Fut<Vec<Track>>, list| -> Fut<Vec<Track>> {
            let by = self.sort_order(list);
            Box::pin(async move { tracks.await.map(|t| sort::sorted(t, by)) })
        };
        Some(match *source {
            Source::Flow => b.mix(dz_deezer::mix::flow_mix().id),
            Source::Favourites => sorted(b.favourite_tracks(), SortList::Favourites),
            Source::Track(_) => return None,
            Source::Album(id) => {
                let album = b.album(id);
                Box::pin(async move { album.await.map(|a| a.tracks) })
            }
            Source::Playlist(id) => {
                let playlist = b.playlist(id);
                let tracks = async move { playlist.await.map(|p| p.tracks) };
                sorted(Box::pin(tracks), SortList::Tracks)
            }
            Source::Artist(id) => {
                let artist = b.artist(id);
                Box::pin(async move { artist.await.map(|a| a.top_tracks) })
            }
        })
    }

    /// The tracks of `source`, when they are there already.
    fn loaded_tracks(&self, source: &Source) -> Option<Vec<Track>> {
        match source {
            Source::Flow => None,
            Source::Favourites => self.favourites(),
            Source::Track(id) => self.known_track(*id).map(|t| vec![t]),
            Source::Album(id) => Some(self.albums.get(id)?.get()?.tracks.clone()),
            Source::Playlist(id) => {
                let playlist = self.playlists.get(id)?.get()?;
                let by = self.sort_order(SortList::Tracks);
                Some(arranged(&playlist.tracks, by))
            }
            Source::Artist(id) => Some(self.artists.get(id)?.get()?.top_tracks.clone()),
        }
    }

    fn tracks_answer(&mut self, source: &Source, tracks: &[Track]) -> Answer {
        let given = &mut self.remote.given;
        given.add_tracks(tracks);
        match source {
            Source::Album(id) => {
                given.albums.insert(*id);
            }
            Source::Playlist(id) => {
                given.playlists.insert(*id);
            }
            Source::Artist(id) => {
                given.artists.insert(*id);
            }
            Source::Flow | Source::Favourites | Source::Track(_) => {}
        }
        Answer::Tracks(bare_all(tracks))
    }

    /// What a search found, as the phone gets it.
    fn found(&mut self, found: SearchResults) -> SearchResults {
        let given = &mut self.remote.given;
        given.add_tracks(&found.tracks);
        given.albums.extend(found.albums.iter().map(|a| a.id));
        given.artists.extend(found.artists.iter().map(|a| a.id));
        given.playlists.extend(found.playlists.iter().map(|p| p.id));
        if let Some(top) = &found.top {
            given.add(top);
        }
        SearchResults {
            top: found.top.map(item_card),
            tracks: bare_all(&found.tracks),
            albums: found.albums.into_iter().map(album_card).collect(),
            artists: found.artists.into_iter().map(artist_card).collect(),
            playlists: found.playlists.into_iter().map(playlist_card).collect(),
            podcasts: found.podcasts.into_iter().map(podcast_card).collect(),
        }
    }

    /// The library as it is loaded, in the order of its pages.
    fn library_answer(&mut self) -> Answer {
        fn all<T: Sortable + Clone>(app: &App, list: SortList, items: &Loadable<Vec<T>>) -> Vec<T> {
            let items = items.get().map(Vec::as_slice).unwrap_or_default();
            arranged(items, app.sort_order(list))
        }
        let library = &self.library;
        let playlists = all(self, SortList::Playlists, &library.playlists);
        let albums = all(self, SortList::Albums, &library.albums);
        let artists = all(self, SortList::Artists, &library.artists);
        self.listed(&playlists, &albums, &artists)
    }

    fn listed(&mut self, playlists: &[Playlist], albums: &[Album], artists: &[Artist]) -> Answer {
        let given = &mut self.remote.given;
        given.albums.extend(albums.iter().map(|a| a.id));
        given.artists.extend(artists.iter().map(|a| a.id));
        given.playlists.extend(playlists.iter().map(|p| p.id));
        Answer::Library {
            playlists: playlists.iter().cloned().map(playlist_card).collect(),
            albums: albums.iter().cloned().map(album_card).collect(),
            artists: artists.iter().cloned().map(artist_card).collect(),
        }
    }
}
