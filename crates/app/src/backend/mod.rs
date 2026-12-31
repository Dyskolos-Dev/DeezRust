//! The boundary between the UI and everything else.
//!
//! The UI only talks to a [`Backend`]: catalogue and library queries, playback commands,
//! downloads and updates. Every call returns a `'static` future so it can be handed to
//! `iced::Task::perform` as is, and every live change (playback position, download
//! progress…) arrives on the single [`Backend::events`] stream.
//!
//! [`deezer::DeezerBackend`] implements it on top of dz-deezer, dz-player,
//! dz-offline and dz-updater;
//! [`mock::MockBackend`] with believable fake data, to work on the UI (`--mock`).
pub mod deezer;
pub mod mock;
mod mock_data;

use dz_core::settings::UpdateChannel;
use dz_core::{
    Album, AlbumRef, Artist, ArtistRef, Episode, Id, Lyrics, Picture, Playlist, Podcast,
    SearchResults, Section, Settings, Track, User,
};
use iced::futures::future::BoxFuture;
use iced::futures::stream::BoxStream;
use std::collections::HashSet;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

/// What a failure means for the UI, beyond its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ErrorKind {
    #[default]
    Other,
    /// Deezer cannot be reached: worth trying again later.
    Network,
    /// There is no valid session any more: [`BackendEvent::SignedOut`] says so too.
    SignedOut,
}

/// A failed backend call, already phrased for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendError {
    pub text: String,
    pub kind: ErrorKind,
}

impl BackendError {
    pub fn new(text: impl Into<String>) -> Self {
        Self::with_kind(ErrorKind::Other, text)
    }

    pub fn with_kind(kind: ErrorKind, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind,
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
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
    /// Replace the queue and start at `start`. `mix`: the endless source these tracks come
    /// from, which keeps filling the queue when it runs out.
    Play {
        tracks: Vec<Track>,
        start: usize,
        mix: Option<String>,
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
    /// Move an entry of the queue; `to` is its index after the move. "Play next" for an entry
    /// already queued is a move to right after the current track. Out of range: ignored.
    MoveInQueue {
        from: usize,
        to: usize,
    },
    /// Remove what comes after the current track, which goes on.
    ClearUpcoming,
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

/// What a download stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DownloadKey {
    Track(Id),
    Album(Id),
    Playlist(Id),
}

#[derive(Debug, Clone, PartialEq)]
pub enum DownloadState {
    Queued,
    Downloading,
    Paused,
    Done,
    /// Some tracks are missing and nothing is going on (the rest was cancelled).
    Partial,
    Failed(String),
}

impl DownloadState {
    /// Downloading, or about to.
    pub fn is_active(&self) -> bool {
        matches!(self, DownloadState::Queued | DownloadState::Downloading)
    }
}

/// One entry of the download manager (a track, an album or a playlist).
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadItem {
    pub key: DownloadKey,
    pub title: String,
    pub subtitle: String,
    pub picture: Picture,
    pub tracks_total: u32,
    pub tracks_done: u32,
    /// 0.0..=1.0
    pub progress: f32,
    /// On disk.
    pub size_bytes: u64,
    pub state: DownloadState,
}

/// Why nothing downloads at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// The user paused everything.
    User,
    /// No network.
    Offline,
    /// The connection is metered, and the settings say not to use those.
    Metered,
}

/// The downloads, done or not.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Downloads {
    /// Most recent first.
    pub items: Vec<DownloadItem>,
    pub hold: Option<Hold>,
    /// Space used on disk by the offline library.
    pub used_bytes: u64,
    /// Every track available offline.
    pub tracks: Arc<HashSet<Id>>,
    /// Every track waiting or being downloaded.
    pub pending: Arc<HashSet<Id>>,
}

impl Downloads {
    pub fn get(&self, key: DownloadKey) -> Option<&DownloadItem> {
        self.items.iter().find(|d| d.key == key)
    }

    pub fn active(&self) -> usize {
        self.items.iter().filter(|d| d.state.is_active()).count()
    }
}

/// What can be done with a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadAction {
    Pause,
    /// Goes on with a paused, failed or incomplete download.
    Resume,
    /// Stops it; the tracks it already has stay.
    Cancel,
    /// Deletes it from the disk.
    Remove,
    /// Brings an album or a playlist up to date with Deezer.
    Sync,
}

/// What can be listened to without network.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OfflineLibrary {
    /// Most recent first.
    pub tracks: Vec<Track>,
    /// With the tracks available offline only.
    pub albums: Vec<Album>,
    pub playlists: Vec<Playlist>,
}

/// The account of a restored session.
#[derive(Debug, Clone, PartialEq)]
pub struct SignedIn {
    pub user: User,
    /// Deezer cannot be reached: this is the account as it was last seen, and the session opens
    /// by itself when the network is back ([`BackendEvent::Online`]).
    pub offline: bool,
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
    /// Downloaded and checked.
    Ready {
        version: String,
        notes: String,
    },
    Failed(String),
}

/// What can be kept in the library besides tracks.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryItem {
    Album(Album),
    Artist(Artist),
    Playlist(Playlist),
}

/// Live changes pushed by the backend.
#[derive(Debug, Clone, PartialEq)]
pub enum BackendEvent {
    Player(PlayerEvent),
    /// What was playing last time is back, in pause; the events of the player that follow say
    /// what it is.
    Resumed {
        /// The mix that feeds the queue.
        mix: Option<String>,
        /// How much of the current track was heard already.
        heard_ms: u64,
    },
    /// The whole download list, whenever it changes.
    Downloads(Downloads),
    Update(UpdateStatus),
    /// The installer of an update is running and needs the app to quit.
    Quit,
    /// Deezer became reachable (true) or unreachable.
    Online(bool),
    /// The session is no longer valid: log in again. Says why.
    SignedOut(String),
    /// Something went wrong outside a call, e.g. the session could not be saved.
    Error(String),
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
    fn restore_session(&self) -> Fut<Option<SignedIn>>;
    fn login_with_arl(&self, arl: String) -> Fut<User>;
    /// Opens Deezer's login page in a window of its own and waits for the user to log in there;
    /// `None` when they close it first.
    fn login_with_browser(&self) -> Fut<Option<User>>;
    fn logout(&self) -> Fut<()>;

    // Catalogue.
    fn home(&self) -> Fut<Vec<Section>>;
    fn explore(&self) -> Fut<Vec<Section>>;
    /// A page of sections opened from a `page:` mix tile (an Explore genre, mood…).
    fn page(&self, target: String) -> Fut<Vec<Section>>;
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
    /// Recently played tracks, most recent first.
    fn history(&self) -> Fut<Vec<Track>>;
    /// Add an album, artist or playlist to the library, or take it out.
    fn set_saved(&self, item: LibraryItem, saved: bool) -> Fut<()>;
    /// Creates a private playlist holding `tracks`; returns its id.
    fn create_playlist(&self, title: String, tracks: Vec<Track>) -> Fut<Id>;
    fn rename_playlist(&self, id: Id, title: String) -> Fut<()>;
    fn delete_playlist(&self, id: Id) -> Fut<()>;
    fn add_to_playlist(&self, id: Id, tracks: Vec<Track>) -> Fut<()>;
    fn remove_from_playlist(&self, id: Id, tracks: Vec<Track>) -> Fut<()>;
    /// What is available offline.
    fn offline_library(&self) -> Fut<OfflineLibrary>;

    // Playback.
    fn player(&self, command: PlayerCommand) -> Fut<()>;
    fn output_devices(&self) -> Fut<Vec<String>>;

    // Downloads.
    fn download(&self, target: DownloadTarget) -> Fut<()>;
    fn change_download(&self, key: DownloadKey, action: DownloadAction) -> Fut<()>;
    /// Pauses every download, or lets them go on.
    fn pause_downloads(&self, paused: bool) -> Fut<()>;
    fn clear_offline_library(&self) -> Fut<()>;
    /// Moves the offline library to this folder (`None`: the default one).
    fn move_offline_library(&self, folder: Option<PathBuf>) -> Fut<()>;

    // Updates. Their progress comes as [`BackendEvent::Update`].
    fn check_update(&self, channel: UpdateChannel) -> Fut<UpdateStatus>;
    /// Downloads the update on offer.
    fn download_update(&self) -> Fut<()>;
    /// Runs the installer of the downloaded update, which starts the app again afterwards.
    fn install_update(&self) -> Fut<()>;
    /// Never offers this version again.
    fn skip_update(&self) -> Fut<()>;

    /// The app quits: saves what plays, then installs a downloaded update when the settings say
    /// so.
    fn shutdown(&self);
    /// The system may end the app at any moment: saves what plays, for the next start.
    fn save_playback(&self) {}

    /// Settings changed in the UI: apply what concerns the backend (audio, Discord, system…).
    fn apply_settings(&self, settings: Settings) -> Fut<()>;

    /// The live event stream. The UI subscribes to it once.
    fn events(&self) -> BoxStream<'static, BackendEvent>;
}

/// Set in the id of a [`Track`] that stands for a podcast episode: the queue and the player
/// only know tracks, and episode ids overlap track ids.
const EPISODE: Id = 1 << 63;

/// An episode as a queue entry: the podcast takes the place of the album and the artist, the
/// stream URL that of the track token. [`track_episode`] turns it back.
pub fn episode_track(episode: &Episode, podcast: &str) -> Track {
    Track {
        id: episode.id | EPISODE,
        title: episode.title.clone(),
        artists: (!podcast.is_empty())
            .then(|| ArtistRef {
                id: episode.podcast_id,
                name: podcast.to_owned(),
                picture: Picture::default(),
            })
            .into_iter()
            .collect(),
        album: AlbumRef {
            id: episode.podcast_id,
            title: podcast.to_owned(),
            cover: episode.picture.clone(),
        },
        duration_secs: episode.duration_secs,
        track_token: episode.stream_url.clone(),
        readable: true,
        ..Track::default()
    }
}

pub fn is_episode(track: &Track) -> bool {
    track.id & EPISODE != 0
}

/// The episode behind a track made by [`episode_track`].
pub fn track_episode(track: &Track) -> Option<Episode> {
    is_episode(track).then(|| Episode {
        id: track.id & !EPISODE,
        title: track.title.clone(),
        podcast_id: track.album.id,
        picture: track.album.cover.clone(),
        duration_secs: track.duration_secs,
        stream_url: track.track_token.clone(),
        ..Episode::default()
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episodes_travel_as_tracks() {
        let episode = Episode {
            id: 5_001,
            title: "Pilot".into(),
            podcast_id: 12,
            duration_secs: 1_800,
            stream_url: Some("https://podcasts.example.com/1.mp3".into()),
            ..Episode::default()
        };
        let track = episode_track(&episode, "Tech Talk");
        assert!(is_episode(&track));
        assert_ne!(track.id, episode.id);
        assert_eq!(track.artist_names(), "Tech Talk");
        assert_eq!(track_episode(&track), Some(episode));
        let song = Track {
            id: 5_001,
            ..Track::default()
        };
        assert_eq!(track_episode(&song), None);
    }
}
