//! The boundary between the UI and everything else.
//!
//! The UI only talks to a [`Backend`]: catalogue and library queries, playback commands,
//! downloads and updates. Every call returns a `'static` future so it can be handed to
//! `iced::Task::perform` as is, and every live change (playback position, download
//! progress…) arrives on the single [`Backend::events`] stream.
//!
//! [`mock::MockBackend`] implements it with believable fake data so the whole UI runs today;
//! a later task implements it on top of dz-deezer, dz-player, dz-offline, dz-desktop and
//! dz-updater.
pub mod mock;
mod mock_data;

use dz_core::settings::UpdateChannel;
use dz_core::{
    Album, Artist, Id, Lyrics, Picture, Playlist, Podcast, SearchResults, Section, Settings, Track,
    User,
};
use iced::futures::future::BoxFuture;
use iced::futures::stream::BoxStream;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A failed backend call, already phrased for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendError(pub String);

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

pub type BackendResult<T> = Result<T, BackendError>;

/// What every backend call returns.
pub type Fut<T> = BoxFuture<'static, BackendResult<T>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }
}

/// What the UI asks the audio engine to do.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerCommand {
    /// Replace the queue and start at `start`.
    Play {
        tracks: Vec<Track>,
        start: usize,
    },
    TogglePause,
    Next,
    Previous,
    /// Position in milliseconds.
    Seek(u64),
    /// 0.0..=1.0
    SetVolume(f32),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    /// Append at the end of the queue.
    Enqueue(Vec<Track>),
    /// Insert right after the current track.
    PlayNext(Vec<Track>),
    /// Jump to an index of the queue.
    JumpTo(usize),
    RemoveFromQueue(usize),
    /// None = system default.
    SetOutputDevice(Option<String>),
}

/// What the audio engine reports back.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    TrackChanged(Option<Box<Track>>),
    Playing(bool),
    Position {
        position_ms: u64,
        duration_ms: u64,
    },
    Queue {
        tracks: Vec<Track>,
        index: Option<usize>,
    },
    Volume(f32),
    Shuffle(bool),
    Repeat(RepeatMode),
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum DownloadState {
    Queued,
    Downloading,
    Done,
    Failed(String),
}

/// One entry of the download manager (a track, an album or a playlist).
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadItem {
    pub id: u64,
    pub title: String,
    pub subtitle: String,
    pub picture: Picture,
    pub tracks_total: u32,
    pub tracks_done: u32,
    /// 0.0..=1.0
    pub progress: f32,
    pub size_bytes: u64,
    pub state: DownloadState,
}

/// What can be downloaded for offline listening.
#[derive(Debug, Clone, PartialEq)]
pub enum DownloadTarget {
    Track(Track),
    Album(Album),
    Playlist(Playlist),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
        notes: String,
    },
    Downloading {
        version: String,
        progress: f32,
    },
    /// Downloaded, installed at next start.
    Ready {
        version: String,
    },
    Failed(String),
}

/// Live changes pushed by the backend.
#[derive(Debug, Clone, PartialEq)]
pub enum BackendEvent {
    Player(PlayerEvent),
    /// The whole download list, whenever it changes.
    Downloads(Vec<DownloadItem>),
    Update(UpdateStatus),
}

/// A decoded picture, ready for `iced::widget::image::Handle::from_rgba`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// RGBA8, row-major, `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

/// Everything the UI needs from the rest of DeezRust.
pub trait Backend: Send + Sync + 'static {
    // Session.
    /// The account of the saved session, if any.
    fn restore_session(&self) -> Fut<Option<User>>;
    fn login_with_arl(&self, arl: String) -> Fut<User>;
    fn logout(&self) -> Fut<()>;

    // Catalogue.
    fn home(&self) -> Fut<Vec<Section>>;
    fn explore(&self) -> Fut<Vec<Section>>;
    fn search(&self, query: String) -> Fut<SearchResults>;
    fn album(&self, id: Id) -> Fut<Album>;
    fn artist(&self, id: Id) -> Fut<Artist>;
    fn playlist(&self, id: Id) -> Fut<Playlist>;
    fn podcast(&self, id: Id) -> Fut<Podcast>;
    /// The tracks a mix / Flow starts with.
    fn mix(&self, id: String) -> Fut<Vec<Track>>;
    fn lyrics(&self, track_id: Id) -> Fut<Option<Lyrics>>;
    fn picture(&self, picture: Picture, size: u32) -> Fut<RgbaImage>;

    // Library.
    fn favourite_tracks(&self) -> Fut<Vec<Track>>;
    fn set_favourite(&self, track: Track, favourite: bool) -> Fut<()>;
    fn library_playlists(&self) -> Fut<Vec<Playlist>>;
    fn library_albums(&self) -> Fut<Vec<Album>>;
    fn library_artists(&self) -> Fut<Vec<Artist>>;
    fn library_podcasts(&self) -> Fut<Vec<Podcast>>;
    /// Tracks available offline.
    fn offline_tracks(&self) -> Fut<Vec<Track>>;

    // Playback.
    fn player(&self, command: PlayerCommand) -> Fut<()>;
    fn output_devices(&self) -> Fut<Vec<String>>;

    // Downloads.
    fn download(&self, target: DownloadTarget) -> Fut<()>;
    fn cancel_download(&self, id: u64) -> Fut<()>;
    fn clear_offline_library(&self) -> Fut<()>;

    // Updates.
    fn check_update(&self, channel: UpdateChannel) -> Fut<UpdateStatus>;

    /// Settings changed in the UI: apply what concerns the backend (audio, Discord, system…).
    fn apply_settings(&self, settings: Settings) -> Fut<()>;

    /// The live event stream. The UI subscribes to it once.
    fn events(&self) -> BoxStream<'static, BackendEvent>;
}

/// A shareable backend; hashes by identity so it can key an `iced::Subscription`.
#[derive(Clone)]
pub struct BackendHandle(pub Arc<dyn Backend>);

impl BackendHandle {
    pub fn new(backend: impl Backend) -> Self {
        Self(Arc::new(backend))
    }
}

impl std::ops::Deref for BackendHandle {
    type Target = dyn Backend;

    fn deref(&self) -> &Self::Target {
        self.0.as_ref()
    }
}

impl Hash for BackendHandle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (Arc::as_ptr(&self.0) as *const () as usize).hash(state);
    }
}

impl fmt::Debug for BackendHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackendHandle")
    }
}
