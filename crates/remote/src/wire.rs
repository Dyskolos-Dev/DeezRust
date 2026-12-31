//! What goes over the network, in JSON: types of our own, which hold only what the phone shows.
//! The ids are strings: some do not fit a JavaScript number.
use crate::api::{Added, Answer, Command, Language, Party, Place, Query, Repeat, Source, State};
use crate::devices::Proof;
use crate::party::Closed;
use crate::turns::{Refused, WAITING};
use dz_core::{Album, Artist, ArtistRef, Id, Picture, Playlist, Track};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How much of a list the phone gets: more would only slow it down.
const LONGEST_LIST: usize = 500;
/// The part of the queue around the track playing that is sent: this many tracks…
const QUEUE_WINDOW: usize = 200;
/// …which moves by this many at once, to be sent again as seldom as possible.
const QUEUE_STEP: usize = 50;
const LONGEST_TEXT: usize = 300;
const LONGEST_SEARCH: usize = 200;
/// What a guest sees of the queue, after the track playing, and of what a search finds.
const GUEST_QUEUE: usize = 30;
const GUEST_RESULTS: usize = 40;
/// How far from where the phone believes it is the position may be before it is told.
const DRIFT: Duration = Duration::from_millis(700);

/// The side of the pictures that are named; the page asks Deezer for the sizes it needs.
const PICTURE: u32 = 160;

/// The first message of a phone: nothing else is listened to before.
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum First {
    Hello {
        #[serde(flatten)]
        proof: Proof,
    },
    Pair {
        proof: String,
        before: Option<Proof>,
    },
    /// An icon of the home screen without a code asks to join the phone it is on. `key`: its half
    /// of what we will have in common.
    Ask { key: String },
    /// A new guest, who has the code of the party.
    Guest { proof: String, name: String },
    /// A guest who comes back.
    GuestBack { guest: String, proof: String },
}

/// What a phone that came in may say. Not a guest: see [`read_guest`].
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
enum Message {
    Ping,
    /// A code to open the web app from the home screen.
    Home,
    /// A code to open the web app at our name.
    Move,
    /// The phone wants to be forgotten.
    Forget,
    /// What the person says of an icon that asks to join.
    Join {
        id: String,
        yes: bool,
    },
    /// Starts a party, or ends it.
    Party {
        id: u32,
        on: bool,
    },
    /// The QR code for the guests.
    PartyCode,
    SendAway {
        id: u32,
        guest: String,
    },
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Seek {
        ms: u64,
    },
    Volume {
        value: f32,
    },
    Muted {
        on: bool,
    },
    Shuffle {
        on: bool,
    },
    Repeat {
        mode: Mode,
    },
    Favourite {
        track: WireId,
        on: bool,
    },
    Jump {
        index: usize,
        track: WireId,
    },
    Remove {
        /// The phone wants to know if it was done; pages of 1.3.0 do not ask.
        id: Option<u32>,
        index: usize,
        track: WireId,
    },
    Place {
        id: u32,
        index: usize,
        track: WireId,
        to: To,
    },
    Clear {
        id: u32,
        playing: Option<Entry>,
        total: usize,
    },
    AddAll {
        id: u32,
        source: From,
        next: bool,
    },
    Start {
        source: From,
    },
    StartAt {
        source: From,
        track: WireId,
    },
    PlayNext {
        track: WireId,
    },
    Enqueue {
        track: WireId,
    },
    Search {
        id: u32,
        text: String,
    },
    Library {
        id: u32,
    },
    Tracks {
        id: u32,
        source: From,
    },
}

/// What to do with a message.
#[derive(Debug, PartialEq)]
pub enum Wanted {
    Pong,
    Home,
    Move,
    Forget,
    Join {
        id: String,
        yes: bool,
    },
    Party(u32, bool),
    PartyCode,
    SendAway(u32, String),
    Command(Command),
    /// A command to answer.
    Order(u32, Command),
    Query(u32, Query),
}

#[derive(Debug, Clone, Copy)]
struct WireId(Id);

impl<'de> Deserialize<'de> for WireId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map(WireId).map_err(serde::de::Error::custom)
    }
}

/// An entry of the queue, as the phone saw it.
#[derive(Debug, Clone, Copy, Deserialize)]
struct Entry {
    index: usize,
    track: WireId,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum To {
    Next,
    After(Entry),
    Last,
}

impl To {
    fn place(self) -> Place {
        match self {
            To::Next => Place::Next,
            To::After(entry) => Place::After {
                index: entry.index,
                track: entry.track.0,
            },
            To::Last => Place::Last,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Mode {
    Off,
    All,
    One,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum From {
    Flow,
    Favourites,
    Track { id: WireId },
    Album { id: WireId },
    Playlist { id: WireId },
    Artist { id: WireId },
}

impl From {
    fn source(self) -> Source {
        match self {
            From::Flow => Source::Flow,
            From::Favourites => Source::Favourites,
            From::Track { id } => Source::Track(id.0),
            From::Album { id } => Source::Album(id.0),
            From::Playlist { id } => Source::Playlist(id.0),
            From::Artist { id } => Source::Artist(id.0),
        }
    }
}

/// Reads a message; None when it makes no sense.
pub fn read(text: &str) -> Option<Wanted> {
    let command = match serde_json::from_str(text).ok()? {
        Message::Ping => return Some(Wanted::Pong),
        Message::Home => return Some(Wanted::Home),
        Message::Move => return Some(Wanted::Move),
        Message::Forget => return Some(Wanted::Forget),
        Message::Join { id, yes } => return Some(Wanted::Join { id, yes }),
        Message::Party { id, on } => return Some(Wanted::Party(id, on)),
        Message::PartyCode => return Some(Wanted::PartyCode),
        Message::SendAway { id, guest } => return Some(Wanted::SendAway(id, guest)),
        Message::Search { id, text } => {
            return Some(Wanted::Query(id, Query::Search(searched(&text)?)));
        }
        Message::Library { id } => return Some(Wanted::Query(id, Query::Library)),
        Message::Tracks { id, source } => {
            return Some(Wanted::Query(id, Query::Tracks(source.source())))
        }
        Message::Play => Command::Play,
        Message::Pause => Command::Pause,
        Message::Toggle => Command::TogglePause,
        Message::Next => Command::Next,
        Message::Previous => Command::Previous,
        Message::Seek { ms } => Command::Seek(ms),
        Message::Volume { value } if value.is_finite() => Command::SetVolume(value.clamp(0.0, 1.0)),
        Message::Volume { .. } => return None,
        Message::Muted { on } => Command::SetMuted(on),
        Message::Shuffle { on } => Command::SetShuffle(on),
        Message::Repeat { mode } => Command::SetRepeat(match mode {
            Mode::Off => Repeat::Off,
            Mode::All => Repeat::All,
            Mode::One => Repeat::One,
        }),
        Message::Favourite { track, on } => Command::SetFavourite(track.0, on),
        Message::Jump { index, track } => Command::JumpTo {
            index,
            track: track.0,
        },
        Message::Remove { id, index, track } => {
            let track = track.0;
            let command = Command::RemoveFromQueue { index, track };
            return Some(match id {
                Some(id) => Wanted::Order(id, command),
                None => Wanted::Command(command),
            });
        }
        Message::Place {
            id,
            index,
            track,
            to,
        } => {
            let (track, to) = (track.0, to.place());
            let command = Command::MoveInQueue { index, track, to };
            return Some(Wanted::Order(id, command));
        }
        Message::Clear { id, playing, total } => {
            let playing = playing.map(|entry| (entry.index, entry.track.0));
            let command = Command::ClearUpcoming { playing, total };
            return Some(Wanted::Order(id, command));
        }
        Message::AddAll { id, source, next } => {
            let source = source.source();
            return Some(Wanted::Order(id, Command::AddAll { source, next }));
        }
        Message::Start { source } => Command::Start(source.source()),
        Message::StartAt { source, track } => Command::StartAt {
            source: source.source(),
            track: track.0,
        },
        Message::PlayNext { track } => Command::PlayNext(track.0),
        Message::Enqueue { track } => Command::Enqueue(track.0),
    };
    Some(Wanted::Command(command))
}

fn searched(text: &str) -> Option<String> {
    let text = text.trim();
    let fits = !text.is_empty() && text.chars().count() <= LONGEST_SEARCH;
    fits.then(|| text.to_owned())
}

/// All that a guest may say. What is not in this list does not exist for them, whatever is added
/// to [`Message`].
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", deny_unknown_fields)]
enum GuestMessage {
    Ping {},
    Search { id: u32, text: String },
    Add { id: u32, track: WireId },
    TakeBack { id: u32, track: WireId },
}

#[derive(Debug, PartialEq)]
pub enum GuestWants {
    Pong,
    Search(u32, String),
    Add(u32, Id),
    TakeBack(u32, Id),
}

/// Reads a message of a guest; None for anything that they may not ask.
pub fn read_guest(text: &str) -> Option<GuestWants> {
    Some(match serde_json::from_str(text).ok()? {
        GuestMessage::Ping {} => GuestWants::Pong,
        GuestMessage::Search { id, text } => GuestWants::Search(id, searched(&text)?),
        GuestMessage::Add { id, track } => GuestWants::Add(id, track.0),
        GuestMessage::TakeBack { id, track } => GuestWants::TakeBack(id, track.0),
    })
}

/// A track, as a row shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct WireTrack {
    id: String,
    title: String,
    artists: String,
    album: String,
    cover: Option<String>,
    secs: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    explicit: bool,
}

/// An album, a playlist or an artist, as a card shows it.
#[derive(Debug, Serialize)]
struct Card {
    id: String,
    title: String,
    /// Its artists or its author; for a playlist without one, nothing.
    by: Option<String>,
    /// How many tracks, for a playlist.
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<u32>,
    cover: Option<String>,
}

fn picture(picture: &Picture) -> Option<String> {
    crate::assets::drawn_picture(picture).or_else(|| picture.url(PICTURE))
}

fn short(text: &str) -> String {
    text.chars().take(LONGEST_TEXT).collect()
}

fn names(artists: &[ArtistRef]) -> String {
    let names: Vec<_> = artists.iter().map(|a| a.name.as_str()).collect();
    short(&names.join(", "))
}

impl WireTrack {
    fn new(track: &Track) -> Self {
        let version = track.version.as_deref().filter(|v| !v.is_empty());
        let title = match version {
            // Some titles hold it already.
            Some(version) if !track.title.contains(version) => {
                format!("{} {version}", track.title)
            }
            _ => track.title.clone(),
        };
        Self {
            id: track.id.to_string(),
            title: short(&title),
            artists: names(&track.artists),
            album: short(&track.album.title),
            cover: picture(&track.album.cover),
            secs: track.duration_secs,
            explicit: track.explicit,
        }
    }

    fn list(tracks: &[Track]) -> Vec<Self> {
        tracks.iter().take(LONGEST_LIST).map(Self::new).collect()
    }
}

impl Card {
    fn new(id: Id, title: &str, by: Option<String>, count: Option<u32>, cover: &Picture) -> Self {
        Self {
            id: id.to_string(),
            title: short(title),
            by: by.filter(|by| !by.is_empty()),
            count,
            cover: picture(cover),
        }
    }

    fn albums(albums: &[Album]) -> Vec<Self> {
        let card = |a: &Album| Self::new(a.id, &a.title, Some(names(&a.artists)), None, &a.cover);
        albums.iter().take(LONGEST_LIST).map(card).collect()
    }

    fn artists(artists: &[Artist]) -> Vec<Self> {
        let card = |a: &Artist| Self::new(a.id, &a.name, None, None, &a.picture);
        artists.iter().take(LONGEST_LIST).map(card).collect()
    }

    fn playlists(playlists: &[Playlist]) -> Vec<Self> {
        let card = |p: &Playlist| {
            let by = p.creator.as_ref().map(|c| short(&c.name));
            Self::new(p.id, &p.title, by, Some(p.track_count), &p.picture)
        };
        playlists.iter().take(LONGEST_LIST).map(card).collect()
    }
}

/// `build` this early: a page from before an update is loaded again whatever it would say next.
pub fn challenge(nonce: &str, build: &str) -> String {
    json!({"t": "challenge", "nonce": nonce, "build": build}).to_string()
}

pub fn paired(device: &str, hidden_secret: &str) -> String {
    json!({"t": "paired", "device": device, "secret": hidden_secret}).to_string()
}

/// Why a phone may not come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Refusal {
    /// The code is wrong, used or expired.
    Code,
    /// The phone is not known (any more).
    Device,
    /// Too many tries: later.
    Busy,
    /// The party ended, or this is not its code.
    Over,
    /// The party has all the guests it takes.
    Full,
    /// The owner sent this guest away.
    SentAway,
}

impl std::convert::From<Closed> for Refusal {
    fn from(closed: Closed) -> Self {
        match closed {
            Closed::Over => Refusal::Over,
            Closed::Full => Refusal::Full,
            Closed::SentAway => Refusal::SentAway,
        }
    }
}

pub fn refused(why: Refusal) -> String {
    json!({"t": "refused", "why": why}).to_string()
}

/// `host`: our name on the network, if we answer for one; `address`: where the phone reached us.
/// Both as a browser writes them, with the port.
pub fn welcome(computer: &str, build: &str, host: Option<&str>, address: SocketAddr) -> String {
    json!({
        "t": "welcome",
        "computer": short(computer),
        "build": build,
        "host": host,
        "address": address.to_string(),
    })
    .to_string()
}

/// `code` is hidden: see [`crate::crypto::hide`].
pub fn home(nonce: &str, code: &str) -> String {
    json!({"t": "home", "nonce": nonce, "code": code}).to_string()
}

/// The same, to open the web app at our name.
pub fn moving(nonce: &str, code: &str) -> String {
    json!({"t": "move", "nonce": nonce, "code": code}).to_string()
}

/// To the icon that asks: our half. Both sides then know the number to show.
pub fn asked(key: &str) -> String {
    json!({"t": "asked", "key": key}).to_string()
}

/// To the icon that was accepted: a code, hidden under what we have in common.
pub fn accepted(nonce: &str, code: &str) -> String {
    json!({"t": "accepted", "nonce": nonce, "code": code}).to_string()
}

/// To the phone the icon is on: it asks, and shows the number hidden here.
pub fn join(id: &str, nonce: &str, number: &str) -> String {
    json!({"t": "join", "id": id, "nonce": nonce, "number": number}).to_string()
}

/// Nothing asks any more.
pub const NO_JOIN: &str = r#"{"t":"join"}"#;
pub const DECLINED: &str = r#"{"t":"declined"}"#;
pub const PONG: &str = r#"{"t":"pong"}"#;
pub const REMOVED: &str = r#"{"t":"removed"}"#;

/// The answer to the query `id`; None when the app gave none.
pub fn answer(id: u32, answer: Option<Answer>) -> String {
    let mut message = match answer {
        Some(Answer::Search(found)) => json!({
            "tracks": WireTrack::list(&found.tracks),
            "albums": Card::albums(&found.albums),
            "artists": Card::artists(&found.artists),
            "playlists": Card::playlists(&found.playlists),
        }),
        Some(Answer::Library {
            playlists,
            albums,
            artists,
        }) => json!({
            "playlists": Card::playlists(&playlists),
            "albums": Card::albums(&albums),
            "artists": Card::artists(&artists),
        }),
        Some(Answer::Tracks(tracks)) => json!({
            "tracks": WireTrack::list(&tracks),
            "total": tracks.len(),
        }),
        Some(Answer::Failed(why)) => json!({"failed": short(&why)}),
        None => json!({"failed": ""}),
    };
    message["t"] = "answer".into();
    message["id"] = id.into();
    message.to_string()
}

/// Whether the order `id` was done.
pub fn done(id: u32, done: bool) -> String {
    json!({"t": "answer", "id": id, "done": done}).to_string()
}

/// The QR code for the guests, to an owner's phone: `modules` are its squares, row by row, eight
/// to a byte, hidden (see [`crate::crypto::hide_bytes`]). `number`: the party it is for.
pub fn party_code(number: u64, nonce: &str, size: usize, modules: &str) -> String {
    let message = json!({
        "t": "partyCode", "number": number, "nonce": nonce, "size": size, "modules": modules,
    });
    message.to_string()
}

/// There is no party any more to show the code of.
pub const NO_PARTY_CODE: &str = r#"{"t":"partyCode"}"#;

// ---- to the guests ----

/// To a new guest: what they come back with. `hidden_secret` is as in [`paired`].
pub fn joined(guest: &str, hidden_secret: &str) -> String {
    json!({"t": "joined", "guest": guest, "secret": hidden_secret}).to_string()
}

/// The party ended.
pub const OVER: &str = r#"{"t":"over"}"#;
pub const SENT_AWAY: &str = r#"{"t":"sentAway"}"#;
/// The guest opened the page again elsewhere.
pub const REPLACED: &str = r#"{"t":"replaced"}"#;
/// A guest may not ask this.
pub const DENIED: &str = r#"{"t":"denied"}"#;

/// The answer to the search `id` of a guest; None when it failed. Tracks, and nothing else.
pub fn guest_found(id: u32, tracks: Option<&[Track]>) -> String {
    let tracks = tracks.map(|tracks| {
        let tracks = tracks.iter().take(GUEST_RESULTS);
        tracks.map(GuestTrack::new).collect::<Vec<_>>()
    });
    json!({"t": "answer", "id": id, "tracks": tracks}).to_string()
}

pub fn guest_added(id: u32, added: Added) -> String {
    let added = match added {
        Added::Yes => "yes",
        Added::Refused(Refused::Playing) => "playing",
        Added::Refused(Refused::Waiting) => "waiting",
        Added::Refused(Refused::Full) => "full",
        Added::Failed => "failed",
    };
    json!({"t": "answer", "id": id, "added": added}).to_string()
}

/// Too much was asked in a short time: later.
pub fn slow_down(id: u32) -> String {
    json!({"t": "answer", "id": id, "slow": true}).to_string()
}

pub fn language(language: Language) -> &'static str {
    match language {
        Language::French => "fr",
        Language::English => "en",
    }
}

/// The state, with when it was true.
#[derive(Debug, Clone)]
pub struct Shown {
    pub state: State,
    pub at: Instant,
    pub language: Language,
    pub party: Option<Party>,
}

impl Shown {
    /// Takes `state` in. False when nothing the phones show changed.
    pub fn publish(&mut self, state: State, now: Instant) -> bool {
        let queue = Arc::ptr_eq(&self.state.queue, &state.queue) || self.state.queue == state.queue;
        // The same Arc on both sides: the queue, long, is not compared twice.
        self.state.queue = state.queue.clone();
        let same = queue && self.state == state && !state.playing;
        self.state = state;
        self.at = now;
        !same
    }

    fn position(&self, now: Instant) -> u64 {
        let position = self.state.position_ms;
        if !self.state.playing {
            return position;
        }
        let since = now.saturating_duration_since(self.at).as_millis();
        let position = position.saturating_add(since.try_into().unwrap_or(u64::MAX));
        match self.state.duration_ms {
            0 => position,
            duration => position.min(duration),
        }
    }
}

/// What a page was told, to tell it only what changed since.
#[derive(Default)]
struct Changes {
    fields: Option<Map<String, Value>>,
    /// The position it was given, when, and whether it moves by itself since.
    position: Option<(u64, Instant, bool)>,
}

impl Changes {
    /// What changed in `fields`, with the position when the page would have it wrong. They hold
    /// the `track` and whether it is `playing`.
    fn since(
        &mut self,
        fields: Map<String, Value>,
        shown: &Shown,
        now: Instant,
    ) -> Map<String, Value> {
        let track_changed = self.changed(&fields, "track");
        let playing_changed = self.changed(&fields, "playing");
        let mut message: Map<_, _> = fields
            .iter()
            .filter(|(name, _)| self.changed(&fields, name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        self.fields = Some(fields);

        let position = shown.position(now);
        let believed = self.position.map(|(position, at, moves)| {
            let since = if moves { now - at } else { Duration::ZERO };
            position.saturating_add(since.as_millis().try_into().unwrap_or(u64::MAX))
        });
        let drifted = believed.is_none_or(|b| u128::from(b.abs_diff(position)) > DRIFT.as_millis());
        if drifted || track_changed || playing_changed {
            message.insert("position".into(), position.into());
            self.position = Some((position, now, shown.state.playing));
        }
        message
    }

    fn changed(&self, fields: &Map<String, Value>, name: &str) -> bool {
        let told = self.fields.as_ref().and_then(|told| told.get(name));
        told != fields.get(name)
    }
}

fn state_message(mut message: Map<String, Value>) -> Option<String> {
    if message.is_empty() {
        return None;
    }
    message.insert("t".into(), "state".into());
    Some(Value::Object(message).to_string())
}

/// What one phone was told.
#[derive(Default)]
pub struct Told {
    changes: Changes,
    queue: Option<(Arc<Vec<Track>>, usize)>,
}

impl Told {
    /// The message that brings the phone up to date, if it needs one.
    pub fn update(&mut self, shown: &Shown, now: Instant) -> Option<String> {
        let state = &shown.state;
        let mut fields = json!({
            "track": state.track.as_ref().map(WireTrack::new),
            "favourite": state.favourite,
            "playing": state.playing,
            "duration": state.duration_ms,
            // In whole thousandths: enough, and a NaN would not be JSON.
            "volume": (state.volume.clamp(0.0, 1.0) * 1000.0) as u32,
            "muted": state.muted,
            "shuffle": state.shuffle,
            "repeat": match state.repeat {
                Repeat::Off => Mode::Off,
                Repeat::All => Mode::All,
                Repeat::One => Mode::One,
            },
            "index": state.index,
            "accent": is_colour(&state.accent).then_some(&state.accent),
            "signedIn": state.signed_in,
            "online": state.online,
            "language": language(shown.language),
            "party": shown.party.as_ref().map(|party| json!({
                "number": party.number,
                "guests": party.guests.iter().map(|g| json!({
                    "id": g.id, "name": g.name, "here": g.connected,
                })).collect::<Vec<_>>(),
                // The entries of the queue they asked for.
                "asked": *state.asked,
            })),
        });
        let fields = std::mem::take(fields.as_object_mut()?);
        let mut message = self.changes.since(fields, shown, now);

        let start = window_start(state.index, state.queue.len());
        let same = self.queue.as_ref().is_some_and(|(queue, from)| {
            *from == start && (Arc::ptr_eq(queue, &state.queue) || *queue == state.queue)
        });
        if !same {
            let end = state.queue.len().min(start + QUEUE_WINDOW);
            message.insert(
                "queue".into(),
                json!({
                    "start": start,
                    "total": state.queue.len(),
                    "tracks": WireTrack::list(&state.queue[start..end]),
                }),
            );
        }
        self.queue = Some((state.queue.clone(), start));
        state_message(message)
    }
}

/// A track, as a guest sees it. On its own, and field by field: what is added to [`WireTrack`]
/// does not reach the guests.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GuestTrack {
    id: String,
    title: String,
    artists: String,
    cover: Option<String>,
    secs: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    explicit: bool,
}

impl GuestTrack {
    fn new(track: &Track) -> Self {
        let track = WireTrack::new(track);
        Self {
            id: track.id,
            title: track.title,
            artists: track.artists,
            cover: track.cover,
            secs: track.secs,
            explicit: track.explicit,
        }
    }
}

/// Who asked for a track.
#[derive(Debug, Serialize)]
struct By<'a> {
    name: &'a str,
    /// The guest who reads it.
    me: bool,
}

/// An entry of the queue, as a guest sees it.
#[derive(Debug, Serialize)]
struct GuestEntry<'a> {
    track: GuestTrack,
    /// Tracks to come up to this one: 1 for the next.
    place: usize,
    by: Option<By<'a>>,
}

/// All that a guest is told of the state: nothing of the library, the account, the computer, the
/// phones, or the other guests but the names on the tracks. Written out here rather than taken
/// from [`Told`], so that what is added for the owner stays with them.
#[derive(Debug, Serialize)]
struct GuestState<'a> {
    language: &'static str,
    accent: Option<&'a str>,
    /// Tracks can be searched.
    ready: bool,
    /// The name of this guest.
    name: &'a str,
    track: Option<GuestTrack>,
    by: Option<By<'a>>,
    playing: bool,
    duration: u64,
    next: Vec<GuestEntry<'a>>,
    /// How many tracks come after those.
    more: usize,
    /// The tracks of this guest that wait, wherever they are.
    mine: Vec<GuestEntry<'a>>,
    /// How many may wait at once.
    limit: usize,
}

/// What one guest was told.
#[derive(Default)]
pub struct GuestTold(Changes);

impl GuestTold {
    /// The message that brings the page of `guest` up to date, if it needs one. None too when
    /// they are not of the party any more.
    pub fn update(&mut self, shown: &Shown, guest: &str, now: Instant) -> Option<String> {
        let Shown { state, party, .. } = shown;
        let guests = &party.as_ref()?.guests;
        let me = guests.iter().find(|g| g.id == guest)?;
        let by = |index: usize| {
            let (_, asked) = state.asked.iter().find(|(i, _)| *i == index)?;
            let name = &guests.iter().find(|g| g.id == *asked)?.name;
            let me = asked == guest;
            Some(By { name, me })
        };
        let first = state.index.map_or(0, |i| i + 1);
        let entry = |index: usize| {
            Some(GuestEntry {
                track: GuestTrack::new(state.queue.get(index)?),
                place: index + 1 - first,
                by: by(index),
            })
        };
        let end = state.queue.len().min(first.saturating_add(GUEST_QUEUE));
        let mine = state.asked.iter();
        let mine = mine.filter(|(index, id)| *index >= first && id == guest);
        let told = GuestState {
            language: language(shown.language),
            accent: is_colour(&state.accent).then_some(&state.accent),
            ready: state.signed_in && state.online,
            name: &me.name,
            track: state.track.as_ref().map(GuestTrack::new),
            by: state.index.and_then(by),
            playing: state.playing,
            duration: state.duration_ms,
            next: (first..end).filter_map(entry).collect(),
            more: state.queue.len().saturating_sub(end.max(first)),
            mine: mine.filter_map(|(index, _)| entry(*index)).collect(),
            limit: WAITING,
        };
        let mut fields = serde_json::to_value(told).ok()?;
        let fields = std::mem::take(fields.as_object_mut()?);
        state_message(self.0.since(fields, shown, now))
    }
}

/// Where the part of the queue that is sent starts.
fn window_start(index: Option<usize>, length: usize) -> usize {
    let before = index.unwrap_or(0).min(length).saturating_sub(QUEUE_STEP);
    before / QUEUE_STEP * QUEUE_STEP
}

fn is_colour(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dz_core::AlbumRef;

    fn track(id: Id) -> Track {
        Track {
            id,
            title: format!("Track {id}"),
            version: Some("(Live)".into()),
            artists: vec![ArtistRef {
                name: "<b>Someone</b>".into(),
                ..ArtistRef::default()
            }],
            album: AlbumRef {
                title: "Album".into(),
                cover: Picture {
                    md5: "abc".into(),
                    kind: "cover".into(),
                },
                ..AlbumRef::default()
            },
            duration_secs: 200,
            isrc: Some("ISRC-SECRET".into()),
            track_token: Some("TOKEN-SECRET".into()),
            gain_db: Some(-8.25),
            ..Track::default()
        }
    }

    fn shown(count: u64, index: usize, now: Instant) -> Shown {
        let queue: Vec<_> = (0..count).map(track).collect();
        let state = State {
            track: queue.get(index).cloned(),
            playing: true,
            position_ms: 1000,
            duration_ms: 200_000,
            volume: 0.5,
            queue: Arc::new(queue),
            index: Some(index),
            accent: "#FF4F1F".into(),
            signed_in: true,
            online: true,
            ..State::default()
        };
        Shown {
            state,
            at: now,
            language: Language::French,
            party: None,
        }
    }

    fn update(told: &mut Told, shown: &Shown, now: Instant) -> Option<Value> {
        told.update(shown, now)
            .map(|text| serde_json::from_str(&text).unwrap())
    }

    fn names(message: &Value) -> Vec<&str> {
        let object = message.as_object().unwrap();
        object.keys().map(String::as_str).collect()
    }

    #[test]
    fn only_what_changed_is_sent() {
        let now = Instant::now();
        let mut shown = shown(3, 0, now);
        let mut told = Told::default();
        let first = update(&mut told, &shown, now).unwrap();
        assert_eq!(first["track"]["title"], "Track 0 (Live)");
        assert_eq!(first["queue"]["tracks"].as_array().unwrap().len(), 3);
        assert_eq!(first["position"], 1000);
        assert_eq!(first["volume"], 500);
        assert!(update(&mut told, &shown, now).is_none());

        shown.state.volume = 0.25;
        let next = update(&mut told, &shown, now).unwrap();
        assert_eq!(names(&next), ["t", "volume"]);

        // The same queue in another Arc is the same queue.
        shown.state.queue = Arc::new(shown.state.queue.to_vec());
        assert!(update(&mut told, &shown, now).is_none());
    }

    #[test]
    fn the_phone_runs_the_position_itself() {
        let start = Instant::now();
        let mut shown = shown(1, 0, start);
        let mut told = Told::default();
        update(&mut told, &shown, start).unwrap();
        for tick in 1..50 {
            let now = start + Duration::from_millis(tick * 250);
            let state = State {
                position_ms: 1000 + tick * 250,
                ..shown.state.clone()
            };
            assert!(shown.publish(state, now));
            assert!(update(&mut told, &shown, now).is_none());
        }
        let now = start + Duration::from_secs(20);
        let state = State {
            position_ms: 90_000,
            ..shown.state.clone()
        };
        shown.publish(state, now);
        // Told late, it is told where it is by then.
        let later = now + Duration::from_millis(100);
        let seek = update(&mut told, &shown, later).unwrap();
        assert_eq!(seek["position"], 90_100);
        assert_eq!(names(&seek), ["position", "t"]);
    }

    #[test]
    fn publishing_the_same_again_wakes_nobody() {
        let now = Instant::now();
        let mut shown = shown(3, 0, now);
        let paused = State {
            playing: false,
            ..shown.state.clone()
        };
        assert!(shown.publish(paused.clone(), now));
        assert!(!shown.publish(paused, now));
    }

    #[test]
    fn a_long_queue_is_sent_around_the_track() {
        let now = Instant::now();
        let mut shown = shown(1000, 420, now);
        let mut told = Told::default();
        let queue = update(&mut told, &shown, now).unwrap()["queue"].clone();
        assert_eq!(
            (&queue["start"], &queue["total"]),
            (&json!(350), &json!(1000))
        );
        assert_eq!(queue["tracks"].as_array().unwrap().len(), QUEUE_WINDOW);
        assert_eq!(queue["tracks"][70]["id"], "420");
        // The next track is in the window already.
        shown.state.index = Some(421);
        assert_eq!(
            names(&update(&mut told, &shown, now).unwrap()),
            ["index", "t"]
        );
        // Whatever the app says, nothing panics.
        shown.state.index = Some(5000);
        update(&mut told, &shown, now).unwrap();
        shown.state.queue = Arc::default();
        update(&mut told, &shown, now).unwrap();
        shown.state.volume = f32::NAN;
        shown.state.accent = "url(evil)".into();
        assert_eq!(
            update(&mut told, &shown, now).unwrap()["accent"],
            Value::Null
        );
    }

    #[test]
    fn nothing_of_the_session_goes_out() {
        let now = Instant::now();
        let told = Told::default().update(&shown(3, 0, now), now).unwrap();
        let tracks = vec![track(1)];
        let album = Album {
            tracks: tracks.clone(),
            label: Some("LABEL-SECRET".into()),
            ..Album::default()
        };
        let found = dz_core::SearchResults {
            tracks: tracks.clone(),
            albums: vec![album.clone()],
            ..Default::default()
        };
        let library = Answer::Library {
            playlists: vec![],
            albums: vec![album],
            artists: vec![],
        };
        let answers = [Answer::Search(found), library, Answer::Tracks(tracks)];
        let answers = answers.into_iter().map(|a| answer(1, Some(a)));
        for text in answers.chain([told]) {
            for secret in ["SECRET", "-8.25", "token", "isrc", "gain", "readable"] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
        }
    }

    /// Moving an entry, then looking where it is.
    #[test]
    fn a_place_is_where_it_says() {
        let after = |index| Place::After { index, track: 0 };
        for (from, to, playing, expected) in [
            (5, Place::Next, Some(2), [0, 1, 2, 5, 3, 4, 6]),
            (1, Place::Next, Some(2), [0, 2, 1, 3, 4, 5, 6]),
            (5, Place::Next, None, [5, 0, 1, 2, 3, 4, 6]),
            (3, Place::Last, Some(2), [0, 1, 2, 4, 5, 6, 3]),
            (6, Place::Last, Some(2), [0, 1, 2, 3, 4, 5, 6]),
            (3, after(5), Some(2), [0, 1, 2, 4, 5, 3, 6]),
            (6, after(3), Some(2), [0, 1, 2, 3, 6, 4, 5]),
            (4, after(3), Some(2), [0, 1, 2, 3, 4, 5, 6]),
            // What was above it has been played since: still to be heard.
            (6, after(1), Some(4), [0, 1, 2, 3, 4, 6, 5]),
        ] {
            let mut queue: Vec<_> = (0..7).collect();
            let entry = queue.remove(from);
            queue.insert(to.index(from, playing, 7), entry);
            assert_eq!(queue, expected, "{from} to {to:?}, playing {playing:?}");
        }
    }

    #[test]
    fn messages_are_read() {
        let command = |c| Some(Wanted::Command(c));
        let order = |id, c| Some(Wanted::Order(id, c));
        let moved = |to| Command::MoveInQueue {
            index: 4,
            track: 5,
            to,
        };
        let cases = [
            (r#"{"t":"ping"}"#, Some(Wanted::Pong)),
            (r#"{"t":"seek","ms":1500}"#, command(Command::Seek(1500))),
            (
                r#"{"t":"volume","value":7}"#,
                command(Command::SetVolume(1.0)),
            ),
            (
                r#"{"t":"jump","index":3,"track":"9223372036854775809"}"#,
                command(Command::JumpTo {
                    index: 3,
                    track: 9_223_372_036_854_775_809,
                }),
            ),
            (
                r#"{"t":"startAt","source":{"kind":"album","id":"12"},"track":"5"}"#,
                command(Command::StartAt {
                    source: Source::Album(12),
                    track: 5,
                }),
            ),
            (
                r#"{"t":"start","source":{"kind":"flow"}}"#,
                command(Command::Start(Source::Flow)),
            ),
            (
                r#"{"t":"search","id":4,"text":"  daft "}"#,
                Some(Wanted::Query(4, Query::Search("daft".into()))),
            ),
            (r#"{"t":"search","id":4,"text":"  "}"#, None),
            (r#"{"t":"seek","ms":-1}"#, None),
            (r#"{"t":"volume","value":1e99}"#, None),
            (r#"{"t":"remove","index":0,"track":"x"}"#, None),
            // As a page of 1.3.0 says it, then as this one does.
            (
                r#"{"t":"remove","index":2,"track":"5"}"#,
                command(Command::RemoveFromQueue { index: 2, track: 5 }),
            ),
            (
                r#"{"t":"remove","id":9,"index":2,"track":"5"}"#,
                order(9, Command::RemoveFromQueue { index: 2, track: 5 }),
            ),
            (
                r#"{"t":"place","id":1,"index":4,"track":"5","to":"next"}"#,
                order(1, moved(Place::Next)),
            ),
            (
                r#"{"t":"place","id":1,"index":4,"track":"5","to":"last"}"#,
                order(1, moved(Place::Last)),
            ),
            (
                r#"{"t":"place","id":1,"index":4,"track":"5","to":{"after":{"index":7,"track":"8"}}}"#,
                order(1, moved(Place::After { index: 7, track: 8 })),
            ),
            (
                r#"{"t":"place","id":1,"index":4,"track":"5","to":"first"}"#,
                None,
            ),
            (
                r#"{"t":"place","id":1,"index":4,"track":"5","to":{"after":{"index":7}}}"#,
                None,
            ),
            (r#"{"t":"place","index":4,"track":"5","to":"next"}"#, None),
            (
                r#"{"t":"clear","id":2,"playing":{"index":3,"track":"8"},"total":9}"#,
                order(
                    2,
                    Command::ClearUpcoming {
                        playing: Some((3, 8)),
                        total: 9,
                    },
                ),
            ),
            (
                r#"{"t":"clear","id":2,"playing":null,"total":9}"#,
                order(
                    2,
                    Command::ClearUpcoming {
                        playing: None,
                        total: 9,
                    },
                ),
            ),
            (r#"{"t":"clear","id":2}"#, None),
            (
                r#"{"t":"addAll","id":3,"source":{"kind":"playlist","id":"12"},"next":true}"#,
                order(
                    3,
                    Command::AddAll {
                        source: Source::Playlist(12),
                        next: true,
                    },
                ),
            ),
            (r#"{"t":"hello","device":"a","proof":"b"}"#, None),
            (r#"{"t":"move"}"#, Some(Wanted::Move)),
            (r#"{"t":"quit"}"#, None),
            ("", None),
        ];
        for (text, wanted) in cases {
            assert_eq!(read(text), wanted, "{text}");
        }
    }

    #[test]
    fn a_guest_has_four_things_to_say() {
        let read = |value: Value| read_guest(&value.to_string());
        assert!(matches!(read(json!({"t": "ping"})), Some(GuestWants::Pong)));
        let search = json!({"t": "search", "id": 1, "text": " été "});
        assert!(matches!(read(search), Some(GuestWants::Search(1, text)) if text == "été"));
        let add = json!({"t": "add", "id": 2, "track": "12"});
        assert!(matches!(read(add), Some(GuestWants::Add(2, 12))));
        let back = json!({"t": "takeBack", "id": 3, "track": "12"});
        assert!(matches!(read(back), Some(GuestWants::TakeBack(3, 12))));
        for refused in [
            json!({"t": "next"}),
            json!({"t": "search", "id": 1, "text": "  "}),
            json!({"t": "search", "id": 1, "text": "a".repeat(LONGEST_SEARCH + 1)}),
            json!({"t": "add", "id": 1, "track": "12", "next": true}),
            json!({"t": "add", "id": 1, "track": "-1"}),
            json!({"t": "add", "id": 1}),
            json!(null),
        ] {
            assert!(read(refused.clone()).is_none(), "{refused}");
        }
    }

    #[test]
    fn a_guest_sees_who_added_what_and_nothing_else() {
        let now = Instant::now();
        let guest = |id: &str, name: &str| crate::api::Guest {
            id: id.into(),
            name: name.into(),
            connected: true,
        };
        let mut shown = shown(40, 2, now);
        shown.state.favourite = true;
        shown.state.asked = Arc::new(vec![
            (2, "id-tom".into()),
            (3, "id-lea".into()),
            (4, "id-gone".into()),
        ]);
        shown.party = Some(Party {
            number: 1,
            guests: vec![guest("id-lea", "Léa"), guest("id-tom", "Tom")],
        });
        let mut told = GuestTold::default();
        let first = told.update(&shown, "id-lea", now).unwrap();
        for hidden in ["id-", "SECRET", "favourite", "volume", "album", "8.25"] {
            assert!(!first.contains(hidden), "{hidden}: {first}");
        }
        let state: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(state["by"], json!({"name": "Tom", "me": false}));
        assert_eq!(state["next"].as_array().unwrap().len(), 30);
        assert_eq!(state["more"], 7);
        assert_eq!(state["next"][0]["by"], json!({"name": "Léa", "me": true}));
        assert_eq!(state["next"][1]["by"], Value::Null, "sent away");
        assert_eq!(state["mine"][0]["place"], 1);
        assert_eq!(state["mine"][0]["track"]["id"], "3");

        // Then only what changed; and what only an owner sees changes nothing.
        shown.state.volume = 0.9;
        shown.state.favourite = false;
        assert_eq!(told.update(&shown, "id-lea", now), None);
        shown.state.playing = false;
        let next: Value =
            serde_json::from_str(&told.update(&shown, "id-lea", now).unwrap()).unwrap();
        assert_eq!(names(&next), ["playing", "position", "t"]);
    }
}
