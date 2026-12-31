//! What the app and the server say to each other. The phone's own wire format is the server's.
use dz_core::{Album, Artist, Id, Playlist, SearchResults, Track};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::oneshot;

/// The port used unless the user chose another one: always the same, so that a paired phone finds
/// DeezRust again and a firewall rule keeps working.
pub const DEFAULT_PORT: u16 = 47_800;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub port: u16,
    /// Where the paired phones are kept (only a hash of their secrets).
    pub devices_file: PathBuf,
    /// This computer, as the phone shows it.
    pub computer: String,
    pub language: Language,
}

/// The web app's language: the one DeezRust is shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    French,
    English,
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("port {0} is already in use")]
    PortTaken(u16),
    #[error("this computer is on no local network")]
    NoNetwork,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// An invitation for one phone: valid once, and not for long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairing {
    /// What the QR code holds.
    pub url: String,
    pub expires_at: Instant,
}

/// A phone that was paired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    /// "iPhone", "Android · Chrome"…
    pub name: String,
    /// Unix seconds.
    pub paired_at: u64,
    pub last_seen: u64,
    pub connected: bool,
}

/// A party that goes on. Its guests may search, add tracks, and take back the ones they added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Party {
    /// Tells one party from the next.
    pub number: u64,
    /// In the order they came, the ones who left included: they may come back.
    pub guests: Vec<Guest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    pub id: String,
    /// The one they gave, cleaned and cut, or "Invité 3". No two guests have the same.
    pub name: String,
    pub connected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

/// Everything the phone shows of the player. Cheap to clone; publishing the same again is free.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub track: Option<Track>,
    pub favourite: bool,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    /// 0.0..=1.0
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub queue: Arc<Vec<Track>>,
    pub index: Option<usize>,
    /// The entries of the queue that guests asked for: their index, and the id of the guest.
    pub asked: Arc<Vec<(usize, String)>>,
    /// The accent the app shows now, as #RRGGBB.
    pub accent: String,
    /// An account is open: without one there is nothing to play.
    pub signed_in: bool,
    pub online: bool,
}

/// What a phone wants done. The app checks every value again (indexes, ids, ranges): the queue
/// may have changed since the phone saw it.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Play,
    Pause,
    TogglePause,
    Next,
    Previous,
    /// Position in milliseconds.
    Seek(u64),
    /// 0.0..=1.0
    SetVolume(f32),
    SetMuted(bool),
    SetShuffle(bool),
    SetRepeat(Repeat),
    /// Adds the track to the favourites, or takes it out.
    SetFavourite(Id, bool),
    /// Plays the entry `index` of the queue, if it still is `track`.
    JumpTo {
        index: usize,
        track: Id,
    },
    RemoveFromQueue {
        index: usize,
        track: Id,
    },
    /// Something the phone was given in answer to a [`Query`].
    Start(Source),
    /// Plays `source` from `track` on: a track the phone saw in its [`Query::Tracks`].
    StartAt {
        source: Source,
        track: Id,
    },
    PlayNext(Id),
    Enqueue(Id),
    /// Moves the entry `index` of the queue, if it still is `track`; the one playing stays.
    MoveInQueue {
        index: usize,
        track: Id,
        to: Place,
    },
    /// Takes out what comes after the track playing, if the queue still is the one the phone
    /// showed: the entry playing, and how many there are in all.
    ClearUpcoming {
        playing: Option<(usize, Id)>,
        total: usize,
    },
    /// A whole list, right after the track playing or at the end of the queue.
    AddAll {
        source: Source,
        next: bool,
    },
}

/// Where an entry of the queue goes. Never before the track playing: it would not be heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Right after the track playing.
    Next,
    /// Right after the entry `index`, if it still is `track`.
    After {
        index: usize,
        track: Id,
    },
    Last,
}

impl Place {
    /// The index an entry gets here, once moved from the index `from`. `playing`: the index of
    /// the track playing, in a queue of `total`.
    pub fn index(self, from: usize, playing: Option<usize>, total: usize) -> usize {
        let first = playing.map_or(0, |i| i + 1);
        // Between which entries, as they are numbered before the move.
        let gap = match self {
            Place::Next => first,
            Place::After { index, .. } => (index + 1).max(first),
            Place::Last => total,
        };
        if from < gap {
            gap - 1
        } else {
            gap
        }
    }
}

/// Something to listen to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Flow,
    Favourites,
    /// One track of the last search, alone.
    Track(Id),
    Album(Id),
    Playlist(Id),
    /// The top tracks of an artist.
    Artist(Id),
}

/// What a phone asks to see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    Search(String),
    /// The user's own playlists, albums and artists.
    Library,
    /// The tracks of an album, a playlist…
    Tracks(Source),
}

#[derive(Debug, Clone, PartialEq)]
// One at a time, on its way to a phone: its size does not matter.
#[allow(clippy::large_enum_variant)]
pub enum Answer {
    Search(SearchResults),
    Library {
        playlists: Vec<Playlist>,
        albums: Vec<Album>,
        artists: Vec<Artist>,
    },
    Tracks(Vec<Track>),
    /// Already phrased for the user.
    Failed(String),
}

#[derive(Debug)]
pub enum Request {
    Command(Command),
    /// A command whose phone wants to know: `reply` says whether it was done, once the state that
    /// shows it was published. Dropping it is a no.
    Order {
        command: Command,
        reply: oneshot::Sender<bool>,
    },
    /// Dropping `reply` tells the phone that it failed.
    Query {
        query: Query,
        reply: oneshot::Sender<Answer>,
    },
    /// The phones, after one was paired, came, left or was removed.
    Devices(Vec<Device>),
    /// The party, after it started, a guest came or left, and None once it ended. Nothing a guest
    /// asked before that is answered any more.
    Party(Option<Party>),
    Guest(GuestRequest),
}

/// All that a guest can ask. Dropping `reply` tells them that it failed.
#[derive(Debug)]
pub enum GuestRequest {
    /// The tracks found; None when the search failed.
    Search {
        text: String,
        reply: oneshot::Sender<Option<Vec<Track>>>,
    },
    /// A track that a guest was given in answer to a search: the app checks it.
    Add {
        guest: String,
        track: Id,
        /// Told once the state that shows it was published.
        reply: oneshot::Sender<Added>,
    },
    /// One of their own, which was not played yet.
    TakeBack {
        guest: String,
        track: Id,
        reply: oneshot::Sender<bool>,
    },
}

/// What became of a track that a guest wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    Yes,
    Refused(crate::turns::Refused),
    Failed,
}

/// An address of this computer that a phone may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub ip: IpAddr,
    /// The network interface: "Wi-Fi", "eth0"…
    pub interface: String,
}
