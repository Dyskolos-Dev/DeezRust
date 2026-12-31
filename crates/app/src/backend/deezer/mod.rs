//! The real backend: Deezer through dz-deezer, sound through dz-player.
//!
//! - this module: the session, the catalogue and the library, errors and connectivity;
//! - [`playback`]: streams for the player, its events, mixes, listen logging;
//! - [`pictures`]: artwork and its disk cache;
//! - [`resume`]: what was playing, kept for the next start;
//! - [`offline`]: downloads and the offline library;
//! - [`updates`]: new versions of DeezRust;
//! - [`session_store`]: the saved ARL;
//! - [`login`]: the app's side of the login window.
//!
//! Everything runs on a Tokio runtime of its own, so that streams outlive the UI task that
//! started them and the player's threads can wait on it.
//!
//! Without network, the account as last seen stands in for the session, the library of downloads
//! answers for what it has, and the session opens by itself when the network is back.
mod login;
mod offline;
mod pictures;
mod playback;
mod resume;
mod session_store;
mod updates;

use super::{
    Backend, BackendError, BackendEvent, BackendResult, DownloadAction, DownloadKey,
    DownloadTarget, ErrorKind, Fut, LibraryItem, OfflineLibrary, PlayerCommand, PlayerEvent,
    RepeatMode, RgbaImage, SignedIn, UpdateStatus,
};
use crate::i18n::{I18n, Lang};
use dz_core::settings::UpdateChannel;
use dz_core::{
    Album, Artist, AudioQuality, Id, Item, Lyrics, Mix, Picture, Playlist, Podcast, SearchResults,
    Section, Settings, Track, User,
};
use dz_deezer::{Error, Favorite, MixKind, Session, SessionState};
use dz_player::{OutputKind, Player};
use iced::futures::stream::{self, BoxStream, StreamExt};
use offline::Offline;
use pictures::Pictures;
use resume::Resume;
use session_store::{OutOfReach, SavedSession, SessionStore};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockWriteGuard};
use std::time::Duration;
use tokio::sync::broadcast;
use updates::Updates;

const DEEZER_HOST: &str = "www.deezer.com:443";
/// How often to look for the network once it is lost.
const PROBE_EVERY: Duration = Duration::from_secs(4);
/// Episodes a podcast comes with, and how many more to ask for.
const FIRST_EPISODES: u32 = 50;
const MORE_EPISODES: u32 = 200;
const DISCOGRAPHY: u32 = 100;

pub struct DeezerBackend {
    shared: Arc<Shared>,
    player: Player,
    resume: Arc<Resume>,
    updates: Arc<Updates>,
    /// Only `None` while dropping.
    runtime: Option<tokio::runtime::Runtime>,
}

/// Where the backend keeps its files; the offline library is where the settings say.
struct Folders {
    session: PathBuf,
    pictures: PathBuf,
    /// The key of the offline library.
    offline_key: PathBuf,
    updates: PathBuf,
    /// The version of DeezRust the user skipped, and what was playing.
    config: PathBuf,
    /// Protects the session and the key of the offline library.
    #[cfg(not(windows))]
    vault: dz_offline::Vault,
}

/// The mix that fills the queue; `generation` tells two plays of the same mix apart.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlayingMix {
    id: String,
    generation: u64,
}

/// What the user cleared from the mix playing, which must not bring it back at once.
#[derive(Default)]
struct Cleared {
    /// Of which play of a mix.
    generation: u64,
    tracks: Vec<Track>,
}

struct Shared {
    session: RwLock<Option<Session>>,
    /// The ARL to open a session with once there is a network.
    waiting: Mutex<Option<SavedArl>>,
    /// Held while signing in again for another language.
    relogin: tokio::sync::Mutex<()>,
    settings: RwLock<Settings>,
    store: SessionStore,
    pictures: Pictures,
    offline: Offline,
    events: broadcast::Sender<BackendEvent>,
    online: AtomicBool,
    /// The last generation given, and the mix playing.
    mix: Mutex<(u64, Option<PlayingMix>)>,
    cleared: Mutex<Cleared>,
    /// More tracks of the mix are being fetched.
    extending: AtomicBool,
    /// Why tracks could not be opened, in the user's words.
    failures: Mutex<HashMap<Id, String>>,
    /// The quality each track was last opened at.
    qualities: Mutex<HashMap<Id, AudioQuality>>,
    /// The task waiting on the login window; aborting it closes the window.
    login_window: Mutex<Option<tokio::task::AbortHandle>>,
}

#[derive(Clone)]
struct SavedArl {
    arl: String,
    /// It comes from the session file, not from the environment.
    saved: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The failure is the connection's, not Deezer's answer.
fn is_network(e: &Error) -> bool {
    matches!(e, Error::Http(_)) && e.is_transient()
}

impl Shared {
    fn i18n(&self) -> I18n {
        let settings = self.settings.read().unwrap_or_else(|e| e.into_inner());
        I18n::new(Lang::resolve(settings.language))
    }

    fn language(&self) -> &'static str {
        match self.i18n().lang {
            Lang::Fr => "fr",
            Lang::En => "en",
        }
    }

    fn quality(&self) -> AudioQuality {
        let settings = self.settings.read().unwrap_or_else(|e| e.into_inner());
        settings.audio.streaming_quality
    }

    fn emit(&self, event: BackendEvent) {
        // Nobody listening yet is fine: a subscriber starts with a snapshot.
        let _ = self.events.send(event);
    }

    fn player_event(&self, event: PlayerEvent) {
        self.emit(BackendEvent::Player(event));
    }

    // ---- session ----

    /// The session, whatever its language.
    fn current(&self) -> BackendResult<Session> {
        let session = {
            let session = self.session.read().unwrap_or_else(|e| e.into_inner());
            session.clone()
        };
        session.ok_or_else(|| {
            let i18n = self.i18n();
            if lock(&self.waiting).is_some() {
                BackendError::with_kind(ErrorKind::Network, i18n.t("error.network"))
            } else {
                BackendError::with_kind(ErrorKind::SignedOut, i18n.t("account.signed_out"))
            }
        })
    }

    fn set_session(&self, session: Option<Session>) {
        *self.session.write().unwrap_or_else(|e| e.into_inner()) = session;
    }

    /// The session, in the language of the settings: Deezer's titles depend on it.
    async fn localized(&self) -> BackendResult<Session> {
        let session = self.current()?;
        if session.language() == self.language() {
            return Ok(session);
        }
        let _guard = self.relogin.lock().await;
        let session = self.current()?;
        let language = self.language();
        if session.language() == language {
            return Ok(session);
        }
        let state = SessionState {
            language: language.to_owned(),
            ..session.state()
        };
        match Session::from_state(state).await {
            Ok(localized) => {
                let mut current = self.session.write().unwrap_or_else(|e| e.into_inner());
                // Not if the user logged out or changed account meanwhile.
                if current.as_ref().is_some_and(|c| c.arl() == localized.arl()) {
                    *current = Some(localized.clone());
                }
                Ok(localized)
            }
            Err(e) => {
                tracing::debug!("cannot switch the session's language: {e}");
                Ok(session)
            }
        }
    }

    async fn sign_in(&self, arl: String) -> Result<Session, Error> {
        Session::from_state(SessionState {
            arl,
            language: self.language().to_owned(),
        })
        .await
    }

    /// Makes a session that the user just opened the current one, and saves it.
    fn install(self: &Arc<Self>, session: Session) -> User {
        let user = session.user();
        self.remember(&session, true);
        lock(&self.waiting).take();
        self.set_session(Some(session));
        self.downloads_back_online();
        user
    }

    /// Saves the session and its account, unless they are already; in the background when there
    /// is a keyring to wait for. `new`: the user just opened it.
    fn remember(self: &Arc<Self>, session: &Session, new: bool) {
        let saved = SavedSession {
            state: session.state(),
            user: Some(session.user()),
        };
        let shared = self.clone();
        let turn = self.store.turn();
        let save = move || {
            if shared.store.load().as_ref() == Some(&saved) {
                return;
            }
            match shared.store.save_in(turn, &saved, new) {
                Err(e) if new => {
                    let detail = e.to_string();
                    let i18n = shared.i18n();
                    let text = i18n.tf("error.session_not_saved", &[("error", &detail)]);
                    shared.emit(BackendEvent::Error(text));
                }
                Err(e) => tracing::warn!("the session was not saved again: {e}"),
                Ok(()) => {}
            }
        };
        if self.store.can_wait() {
            tokio::task::spawn_blocking(save);
        } else {
            save();
        }
    }

    /// The saved session, once the keyring gives it.
    async fn saved_session(self: &Arc<Self>) -> BackendResult<Option<SavedSession>> {
        let shared = self.clone();
        let open = move || shared.store.open(true);
        let opened = if self.store.can_wait() {
            let opened = tokio::task::spawn_blocking(open).await;
            opened.map_err(|e| BackendError::new(e.to_string()))?
        } else {
            open()
        };
        opened.map_err(|OutOfReach| BackendError::new(self.i18n().t("error.session_locked")))
    }

    /// Opens the session of a saved ARL.
    async fn reopen(self: &Arc<Self>, saved: &SavedArl) -> Result<User, Error> {
        let was_waiting = lock(&self.waiting).is_some();
        match self.sign_in(saved.arl.clone()).await {
            // The user logged out, or in with another account, meanwhile.
            Ok(session) if was_waiting && lock(&self.waiting).is_none() => Ok(session.user()),
            Ok(session) => {
                if saved.saved {
                    self.remember(&session, false);
                }
                let user = session.user();
                lock(&self.waiting).take();
                self.set_session(Some(session));
                Ok(user)
            }
            Err(e) => {
                if e.is_auth() && saved.saved {
                    if let Err(e) = self.store.clear() {
                        tracing::warn!("cannot remove the expired session: {e}");
                    }
                }
                Err(e)
            }
        }
    }

    /// A call to Deezer with the current session.
    async fn ask<T, F>(self: &Arc<Self>, f: impl FnOnce(Session) -> F) -> BackendResult<T>
    where
        F: Future<Output = Result<T, Error>>,
    {
        let session = self.localized().await?;
        match f(session.clone()).await {
            Ok(value) => Ok(value),
            Err(e) => Err(self.fail(&session, e).await),
        }
    }

    // ---- errors ----

    fn phrase(&self, e: &Error) -> BackendError {
        let i18n = self.i18n();
        let (kind, text) = match e {
            Error::InvalidArl => (ErrorKind::SignedOut, i18n.t("error.arl_invalid")),
            Error::SessionExpired => (ErrorKind::SignedOut, i18n.t("error.session_expired")),
            e if is_network(e) => (ErrorKind::Network, i18n.t("error.network")),
            Error::NotFound => (ErrorKind::Other, i18n.t("error.not_found")),
            Error::NotAvailable(_) => (ErrorKind::Other, i18n.t("error.not_available")),
            e if e.is_transient() => (ErrorKind::Other, i18n.t("error.server")),
            e => return self.phrase_detail(e),
        };
        BackendError::with_kind(kind, text)
    }

    /// For errors without words of their own.
    fn phrase_detail(&self, e: &Error) -> BackendError {
        let detail = e.to_string();
        BackendError::new(self.i18n().tf("error.deezer", &[("error", &detail)]))
    }

    /// Reacts to a failed call (lost network, expired session) and phrases it.
    async fn fail(self: &Arc<Self>, session: &Session, e: Error) -> BackendError {
        tracing::debug!("Deezer call failed: {e}");
        if is_network(&e) {
            self.went_offline();
        } else if e.is_auth() {
            // One call may be refused for its own reasons: ask for the account to be sure.
            return match session.refresh().await {
                Err(check) if check.is_auth() => self.expired(session),
                _ => self.phrase_detail(&e),
            };
        }
        self.phrase(&e)
    }

    /// Deezer no longer accepts this session: back to the login screen.
    fn expired(&self, session: &Session) -> BackendError {
        let error = self.phrase(&Error::SessionExpired);
        let is_current = {
            let mut current = self.session.write().unwrap_or_else(|e| e.into_inner());
            // Calls running together all fail: the first one reports it.
            let is_current = current.as_ref().is_some_and(|c| c.arl() == session.arl());
            if is_current {
                *current = None;
            }
            is_current
        };
        if is_current {
            if let Err(e) = self.store.clear() {
                tracing::warn!("cannot remove the expired session: {e}");
            }
            self.update_hold();
            self.emit(BackendEvent::SignedOut(error.text.clone()));
        }
        error
    }

    /// No network at start: the account as last seen stands in until `saved` opens its session.
    fn start_without_network(self: &Arc<Self>, saved: SavedArl, user: User) -> SignedIn {
        *lock(&self.waiting) = Some(saved);
        self.went_offline();
        SignedIn {
            user,
            offline: true,
        }
    }

    /// Tells the UI the network is gone, and watches for its return. Needs the runtime.
    fn went_offline(self: &Arc<Self>) {
        if !self.online.swap(false, Ordering::AcqRel) {
            return;
        }
        self.emit(BackendEvent::Online(false));
        self.update_hold();
        let shared = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(PROBE_EVERY).await;
                if shared.reachable().await {
                    shared.online.store(true, Ordering::Release);
                    shared.emit(BackendEvent::Online(true));
                    shared.downloads_back_online();
                    return;
                }
            }
        });
    }

    async fn reachable(self: &Arc<Self>) -> bool {
        let connect = tokio::net::TcpStream::connect(DEEZER_HOST);
        let connected = tokio::time::timeout(PROBE_EVERY, connect).await;
        if !matches!(connected, Ok(Ok(_))) {
            return false;
        }
        let waiting = lock(&self.waiting).clone();
        if let Some(saved) = waiting {
            // Started without network: this is the first chance to open the session.
            return match self.reopen(&saved).await {
                Ok(_) => true,
                Err(e) if e.is_auth() => {
                    lock(&self.waiting).take();
                    let error = self.phrase(&Error::SessionExpired);
                    self.emit(BackendEvent::SignedOut(error.text));
                    true
                }
                Err(_) => false,
            };
        }
        let Ok(session) = self.current() else {
            return true;
        };
        // A Wi-Fi login page accepts connections too: make sure it is Deezer.
        match session.refresh().await {
            Err(e) if is_network(&e) => false,
            Err(e) if e.is_auth() => {
                self.expired(&session);
                true
            }
            _ => true,
        }
    }

    // ---- playback ----

    fn mix(&self) -> Option<PlayingMix> {
        lock(&self.mix).1.clone()
    }

    fn set_mix(&self, id: Option<String>) {
        let mut mix = lock(&self.mix);
        mix.0 += 1;
        let generation = mix.0;
        mix.1 = id.map(|id| PlayingMix { id, generation });
    }

    /// What comes after the current track of `queue` is about to be cleared.
    fn note_cleared(&self, queue: dz_player::QueueSnapshot) {
        let Some(mix) = self.mix() else {
            return;
        };
        let mut cleared = lock(&self.cleared);
        if cleared.generation != mix.generation {
            *cleared = Cleared {
                generation: mix.generation,
                tracks: Vec::new(),
            };
        }
        let next = queue.current.map_or(0, |i| i + 1);
        cleared.tracks.extend(queue.tracks.into_iter().skip(next));
    }

    /// What was cleared from this play of a mix.
    fn cleared(&self, mix: &PlayingMix) -> Vec<Track> {
        let cleared = lock(&self.cleared);
        if cleared.generation == mix.generation {
            cleared.tracks.clone()
        } else {
            Vec::new()
        }
    }

    fn note_failure(&self, id: Id, text: String) {
        lock(&self.failures).insert(id, text);
    }

    fn forget_failure(&self, id: Id) {
        lock(&self.failures).remove(&id);
    }

    fn note_quality(&self, id: Id, quality: AudioQuality) {
        let mut qualities = lock(&self.qualities);
        if qualities.len() > 1_000 {
            qualities.clear();
        }
        qualities.insert(id, quality);
    }

    fn quality_of(&self, id: Id) -> AudioQuality {
        let known = lock(&self.qualities).get(&id).copied();
        known.unwrap_or_else(|| self.quality())
    }

    /// What to tell the user about a player error; `message` is the player's own, in English.
    fn playback_error(&self, track: Option<Track>, message: &str) -> String {
        let i18n = self.i18n();
        match track {
            Some(track) => {
                let reason = lock(&self.failures).remove(&track.id);
                let reason = reason.as_deref().unwrap_or(message);
                i18n.tf(
                    "error.playback",
                    &[("title", &track.title), ("error", reason)],
                )
            }
            None => i18n.tf("error.audio_output", &[("error", message)]),
        }
    }
}

impl DeezerBackend {
    /// The installed app's backend: the system's sound output and the user's folders.
    pub fn new(settings: Settings) -> anyhow::Result<Self> {
        let cache = dz_core::paths::cache_dir();
        let folders = Folders {
            session: SessionStore::default_path(),
            pictures: cache.join("pictures"),
            offline_key: dz_offline::LibraryConfig::from_settings(&settings.downloads).key_path,
            updates: cache.join("updates"),
            config: dz_core::paths::config_dir(),
            #[cfg(not(windows))]
            vault: dz_offline::Vault::system(),
        };
        let backend = Self::build(settings, folders, OutputKind::Device)?;
        if let Some(runtime) = &backend.runtime {
            runtime.spawn(backend.updates.clone().run());
        }
        Ok(backend)
    }

    /// For `examples/showcase.rs`: the account of the saved session, without sound or update
    /// checks; pictures, offline library and update files of its own in `scratch`.
    #[doc(hidden)]
    #[allow(dead_code, reason = "used by examples/showcase.rs only")]
    pub fn showcase(mut settings: Settings, scratch: &std::path::Path) -> anyhow::Result<Self> {
        settings.downloads.folder = Some(scratch.join("offline"));
        let folders = Folders {
            session: SessionStore::default_path(),
            pictures: scratch.join("pictures"),
            offline_key: scratch.join("offline-key"),
            updates: scratch.join("updates"),
            config: scratch.join("config"),
            #[cfg(not(windows))]
            vault: dz_offline::Vault::system(),
        };
        let output = OutputKind::Null(dz_player::NullOutput::default());
        Self::build(settings, folders, output)
    }

    fn build(settings: Settings, folders: Folders, output: OutputKind) -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("deezrust-net")
            .enable_all()
            .build()?;
        let audio = settings.audio.clone();
        let store = SessionStore::new(folders.session);
        let offline = Offline::new(folders.offline_key);
        #[cfg(not(windows))]
        let (store, offline) = (
            store.with_vault(folders.vault.clone()),
            offline.with_vault(folders.vault),
        );
        let shared = Arc::new(Shared {
            session: RwLock::new(None),
            waiting: Mutex::new(None),
            relogin: tokio::sync::Mutex::new(()),
            settings: RwLock::new(settings),
            store,
            pictures: Pictures::new(folders.pictures),
            offline,
            events: broadcast::channel(512).0,
            online: AtomicBool::new(true),
            mix: Mutex::new((0, None)),
            cleared: Mutex::default(),
            extending: AtomicBool::new(false),
            failures: Mutex::new(HashMap::new()),
            qualities: Mutex::new(HashMap::new()),
            login_window: Mutex::new(None),
        });
        {
            // Before the player, which may want a downloaded track at once.
            let _inside = runtime.enter();
            shared.start_offline();
        }
        let updates = Updates::new(shared.clone(), folders.updates, folders.config.clone());
        let source = playback::Source {
            shared: shared.clone(),
            runtime: runtime.handle().clone(),
        };
        let player = Player::with_output(Arc::new(source), audio, output)?;
        let resume = Resume::new(&folders.config, shared.clone(), player.clone())?;
        playback::follow(
            shared.clone(),
            player.clone(),
            resume.clone(),
            runtime.handle().clone(),
        )?;
        let cleaner = shared.clone();
        runtime.spawn_blocking(move || cleaner.pictures.prune());
        Ok(Self {
            shared,
            player,
            resume,
            updates: Arc::new(updates),
            runtime: Some(runtime),
        })
    }

    /// Runs a future on the backend's runtime. It goes on even if the UI drops the result.
    fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = BackendResult<T>> + Send + 'static,
    ) -> Fut<T> {
        let Some(runtime) = &self.runtime else {
            return Box::pin(async { Err(BackendError::new("shutting down")) });
        };
        let task = runtime.spawn(future);
        Box::pin(async move {
            task.await
                .unwrap_or_else(|e| Err(BackendError::new(e.to_string())))
        })
    }

    /// A call to Deezer with the current session.
    fn call<T, F>(&self, f: impl FnOnce(Session) -> F + Send + 'static) -> Fut<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        let shared = self.shared.clone();
        self.spawn(async move { shared.ask(f).await })
    }

    fn refuse<T: Send + 'static>(&self, text: &str) -> Fut<T> {
        let error = BackendError::new(text);
        Box::pin(async move { Err(error) })
    }

    fn run(&self, command: PlayerCommand) {
        let readable = |mut tracks: Vec<Track>| {
            tracks.retain(|t| t.readable);
            tracks
        };
        match command {
            PlayerCommand::Play { tracks, start, mix } => {
                self.resume.begin(true);
                self.shared.set_mix(mix);
                let (tracks, start) = playback::playable(tracks, start);
                self.player.set_queue(tracks, start);
            }
            PlayerCommand::TogglePause => self.player.toggle(),
            PlayerCommand::Next => self.player.next(),
            PlayerCommand::Previous => self.player.previous(),
            PlayerCommand::Seek(ms) => self.player.seek(ms),
            PlayerCommand::SetVolume(volume) => {
                self.settings_mut().audio.volume = volume;
                self.player.set_volume(volume);
            }
            PlayerCommand::SetShuffle(on) => self.player.set_shuffle(on),
            PlayerCommand::SetRepeat(mode) => self.player.set_repeat(match mode {
                RepeatMode::Off => dz_player::RepeatMode::Off,
                RepeatMode::All => dz_player::RepeatMode::All,
                RepeatMode::One => dz_player::RepeatMode::One,
            }),
            PlayerCommand::Enqueue(tracks) => {
                self.resume.begin(false);
                self.player.append(readable(tracks));
                self.start_if_idle();
            }
            PlayerCommand::PlayNext(tracks) => {
                self.resume.begin(false);
                self.player.play_next(readable(tracks));
                self.start_if_idle();
            }
            PlayerCommand::JumpTo(index) => self.player.play_index(index),
            PlayerCommand::RemoveFromQueue(index) => self.player.remove(index),
            PlayerCommand::MoveInQueue { from, to } => self.player.move_track(from, to),
            PlayerCommand::ClearUpcoming => {
                self.shared.note_cleared(self.player.status().queue);
                self.player.clear_upcoming();
            }
            PlayerCommand::SetOutputDevice(name) => {
                let mut settings = self.settings_mut();
                // The settings often brought it already.
                if settings.audio.output_device != name {
                    settings.audio.output_device.clone_from(&name);
                    self.player.set_output_device(name);
                }
            }
        }
    }

    /// Adding to an empty queue plays.
    fn start_if_idle(&self) {
        if self.player.status().track.is_none() {
            self.player.play();
        }
    }

    fn settings_mut(&self) -> RwLockWriteGuard<'_, Settings> {
        self.shared
            .settings
            .write()
            .unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for DeezerBackend {
    fn drop(&mut self) {
        // Stopping is not what the user did.
        self.resume.leave();
        self.player.stop();
        if let Some(runtime) = self.runtime.take() {
            // Dropping it would wait for its tasks, which async code must not do.
            runtime.shutdown_background();
        }
    }
}

/// Brings back what `user` was playing last time.
async fn put_back(resume: Arc<Resume>, user: &User) {
    let account = user.id;
    let opened = tokio::task::spawn_blocking(move || resume.open(account)).await;
    if let Err(e) = opened {
        tracing::warn!("what was playing does not come back: {e}");
    }
}

fn ids(tracks: &[Track]) -> Vec<Id> {
    tracks.iter().map(|t| t.id).collect()
}

/// Deezer's own home page has Flow; the charts that replace it when it fails do not.
fn with_flow(mut sections: Vec<Section>, i18n: I18n) -> Vec<Section> {
    let is_flow = |item: &Item| match item {
        Item::Mix(m) => matches!(MixKind::parse(&m.id), Some(MixKind::Flow { .. })),
        _ => false,
    };
    if !sections.iter().any(|s| s.items.iter().any(is_flow)) {
        let flow = Section {
            title: "Flow".to_owned(),
            subtitle: Some(i18n.t("home.flow").to_owned()),
            items: vec![Item::Mix(dz_deezer::mix::flow_mix())],
        };
        sections.insert(0, flow);
    }
    sections
}

async fn favorite(session: &Session, what: Favorite, on: bool) -> Result<(), Error> {
    if on {
        session.add_favorite(what).await
    } else {
        session.remove_favorite(what).await
    }
}

impl Backend for DeezerBackend {
    fn restore_session(&self) -> Fut<Option<SignedIn>> {
        let (shared, resume) = (self.shared.clone(), self.resume.clone());
        self.spawn(async move {
            // Opened meanwhile, when the network came back.
            if let Ok(session) = shared.current() {
                return Ok(Some(SignedIn {
                    user: session.user(),
                    offline: false,
                }));
            }
            // For development: an ARL from the environment, never saved.
            let from_env = std::env::var("DEEZER_ARL").ok().filter(|a| !a.is_empty());
            let (saved, user) = match from_env {
                Some(arl) => (SavedArl { arl, saved: false }, None),
                None => match shared.saved_session().await? {
                    Some(s) => {
                        let arl = s.state.arl;
                        (SavedArl { arl, saved: true }, s.user)
                    }
                    None => return Ok(None),
                },
            };
            match shared.reopen(&saved).await {
                Ok(user) => {
                    shared.downloads_back_online();
                    put_back(resume, &user).await;
                    Ok(Some(SignedIn {
                        user,
                        offline: false,
                    }))
                }
                Err(e) if e.is_auth() => Err(shared.phrase(&Error::SessionExpired)),
                Err(e) => {
                    let error = shared.phrase(&e);
                    match user {
                        Some(user) if is_network(&e) => {
                            let signed_in = shared.start_without_network(saved, user);
                            put_back(resume, &signed_in.user).await;
                            Ok(Some(signed_in))
                        }
                        _ => Err(error),
                    }
                }
            }
        })
    }

    fn login_with_arl(&self, arl: String) -> Fut<User> {
        let (shared, resume) = (self.shared.clone(), self.resume.clone());
        self.spawn(async move {
            match shared.sign_in(arl).await {
                Ok(session) => {
                    // The login window has no use any more.
                    if let Some(window) = lock(&shared.login_window).take() {
                        window.abort();
                    }
                    let user = shared.install(session);
                    put_back(resume, &user).await;
                    Ok(user)
                }
                Err(e) => Err(shared.phrase(&e)),
            }
        })
    }

    fn login_with_browser(&self) -> Fut<Option<User>> {
        let (shared, resume) = (self.shared.clone(), self.resume.clone());
        let Some(runtime) = &self.runtime else {
            return Box::pin(async { Ok(None) });
        };
        let task = runtime.spawn(async move {
            let Some(session) = login::ask(&shared).await? else {
                return Ok(None);
            };
            let user = shared.install(session);
            put_back(resume, &user).await;
            Ok(Some(user))
        });
        let previous = lock(&self.shared.login_window).replace(task.abort_handle());
        if let Some(previous) = previous {
            previous.abort();
        }
        Box::pin(async move {
            match task.await {
                Ok(result) => result,
                Err(e) if e.is_cancelled() => Ok(None),
                Err(e) => Err(BackendError::new(e.to_string())),
            }
        })
    }

    fn logout(&self) -> Fut<()> {
        // First of all: a session still on disk would come back at the next start.
        if let Err(e) = self.shared.store.clear() {
            return self.refuse(&e.to_string());
        }
        let waiting = lock(&self.shared.waiting).take();
        if waiting.is_none() && self.shared.current().is_err() {
            // Deezer ended the session: the same account may be back in a minute.
            self.resume.close();
        } else {
            self.resume.forget();
        }
        self.shared.set_session(None);
        self.shared.update_hold();
        self.shared.set_mix(None);
        self.player.clear_queue();
        Box::pin(async { Ok(()) })
    }

    fn home(&self) -> Fut<Vec<Section>> {
        let shared = self.shared.clone();
        self.call(|s| async move { Ok(with_flow(s.home().await?, shared.i18n())) })
    }

    fn explore(&self) -> Fut<Vec<Section>> {
        self.call(|s| async move { s.explore().await })
    }

    fn page(&self, target: String) -> Fut<Vec<Section>> {
        self.call(|s| async move { s.page(&target).await })
    }

    fn search(&self, query: String) -> Fut<SearchResults> {
        self.call(|s| async move { s.search(query.trim()).await })
    }

    fn album(&self, id: Id) -> Fut<Album> {
        let shared = self.shared.clone();
        self.spawn(async move {
            let album = shared.ask(|s| async move { s.album(id).await }).await;
            shared.or_downloaded(album, move |o| o.album(id)).await
        })
    }

    fn artist(&self, id: Id) -> Fut<Artist> {
        self.call(move |s| async move {
            let (artist, releases) =
                tokio::join!(s.artist(id), s.artist_discography(id, 0, DISCOGRAPHY));
            let mut artist = artist?;
            match releases {
                // The artist's page only has the first few.
                Ok(page) if page.items.len() > artist.albums.len() => artist.albums = page.items,
                Ok(_) => {}
                Err(e) => tracing::debug!("no discography: {e}"),
            }
            Ok(artist)
        })
    }

    fn playlist(&self, id: Id) -> Fut<Playlist> {
        let shared = self.shared.clone();
        self.spawn(async move {
            let playlist = shared.ask(|s| async move { s.playlist_full(id).await });
            let playlist = playlist.await;
            if let Ok(playlist) = &playlist {
                let (shared, current) = (shared.clone(), playlist.clone());
                tokio::spawn(async move { shared.sync_playlist(current).await });
            }
            shared
                .or_downloaded(playlist, move |o| o.playlist(id))
                .await
        })
    }

    fn podcast(&self, id: Id) -> Fut<Podcast> {
        self.call(move |s| async move {
            let mut podcast = s.podcast(id).await?;
            if podcast.episodes.len() >= FIRST_EPISODES as usize {
                match s.podcast_episodes(id, FIRST_EPISODES, MORE_EPISODES).await {
                    Ok(page) => podcast.episodes.extend(page.items),
                    Err(e) => tracing::debug!("only the first episodes: {e}"),
                }
            }
            Ok(podcast)
        })
    }

    fn mix(&self, id: String) -> Fut<Vec<Track>> {
        self.call(|s| async move {
            let mix = Mix {
                id,
                ..Mix::default()
            };
            s.mix_tracks(&mix).await
        })
    }

    fn lyrics(&self, track_id: Id) -> Fut<Option<Lyrics>> {
        self.call(move |s| async move { s.lyrics(track_id).await })
    }

    fn picture(&self, picture: Picture, size: u32) -> Fut<RgbaImage> {
        let shared = self.shared.clone();
        self.spawn(async move {
            if let Some(image) = shared.pictures.cached(&picture, size).await {
                return Ok(image);
            }
            let fetched = match shared.current() {
                Ok(session) => match shared.pictures.fetch(&session, &picture, size).await {
                    Ok(image) => return Ok(image),
                    Err(e) => shared.fail(&session, e).await,
                },
                Err(e) => e,
            };
            let copy = shared.clone();
            let cover = pictures::blocking(move || {
                let bytes = copy.offline.cover(&picture);
                let bytes = bytes.ok_or(std::io::ErrorKind::NotFound)?;
                pictures::decode_at(&bytes, size)
            });
            cover.await.map_err(|_| fetched)
        })
    }

    fn favourite_tracks(&self) -> Fut<Vec<Track>> {
        self.call(|s| async move { s.favorite_tracks().await })
    }

    fn set_favourite(&self, track: Track, favourite: bool) -> Fut<()> {
        self.call(move |s| async move { favorite(&s, Favorite::Track(track.id), favourite).await })
    }

    fn library_playlists(&self) -> Fut<Vec<Playlist>> {
        self.call(|s| async move { s.favorite_playlists().await })
    }

    fn library_albums(&self) -> Fut<Vec<Album>> {
        self.call(|s| async move { s.favorite_albums().await })
    }

    fn library_artists(&self) -> Fut<Vec<Artist>> {
        self.call(|s| async move { s.favorite_artists().await })
    }

    fn library_podcasts(&self) -> Fut<Vec<Podcast>> {
        self.call(|s| async move { s.favorite_podcasts().await })
    }

    fn history(&self) -> Fut<Vec<Track>> {
        self.call(|s| async move { s.history().await })
    }

    fn set_saved(&self, item: LibraryItem, saved: bool) -> Fut<()> {
        let what = match item {
            LibraryItem::Album(a) => Favorite::Album(a.id),
            LibraryItem::Artist(a) => Favorite::Artist(a.id),
            LibraryItem::Playlist(p) => Favorite::Playlist(p.id),
        };
        self.call(move |s| async move { favorite(&s, what, saved).await })
    }

    fn create_playlist(&self, title: String, tracks: Vec<Track>) -> Fut<Id> {
        self.call(
            move |s| async move { s.create_playlist(&title, None, false, &ids(&tracks)).await },
        )
    }

    fn rename_playlist(&self, id: Id, title: String) -> Fut<()> {
        self.call(move |s| async move { s.rename_playlist(id, &title).await })
    }

    fn delete_playlist(&self, id: Id) -> Fut<()> {
        self.call(move |s| async move { s.delete_playlist(id).await })
    }

    fn add_to_playlist(&self, id: Id, tracks: Vec<Track>) -> Fut<()> {
        self.call(move |s| async move { s.add_to_playlist(id, &ids(&tracks)).await })
    }

    fn remove_from_playlist(&self, id: Id, tracks: Vec<Track>) -> Fut<()> {
        self.call(move |s| async move { s.remove_from_playlist(id, &ids(&tracks)).await })
    }

    fn offline_library(&self) -> Fut<OfflineLibrary> {
        let shared = self.shared.clone();
        self.spawn(async move {
            let contents = tokio::task::spawn_blocking(move || shared.offline.contents());
            contents.await.map_err(|e| BackendError::new(e.to_string()))
        })
    }

    fn download(&self, target: DownloadTarget) -> Fut<()> {
        let shared = self.shared.clone();
        self.spawn(async move { shared.download(target).await })
    }

    fn change_download(&self, key: DownloadKey, action: DownloadAction) -> Fut<()> {
        let shared = self.shared.clone();
        self.spawn(async move { shared.change_download(key, action).await })
    }

    fn pause_downloads(&self, paused: bool) -> Fut<()> {
        let shared = self.shared.clone();
        self.spawn(async move {
            shared.pause_downloads(paused);
            Ok(())
        })
    }

    fn clear_offline_library(&self) -> Fut<()> {
        let shared = self.shared.clone();
        self.spawn(async move { shared.clear_library().await })
    }

    fn move_offline_library(&self, folder: Option<PathBuf>) -> Fut<()> {
        let shared = self.shared.clone();
        self.spawn(async move { shared.move_library(folder).await })
    }

    fn check_update(&self, channel: UpdateChannel) -> Fut<UpdateStatus> {
        let updates = self.updates.clone();
        self.spawn(async move {
            updates.check(channel, true).await?;
            Ok(updates.status())
        })
    }

    fn download_update(&self) -> Fut<()> {
        let updates = self.updates.clone();
        self.spawn(async move { updates.download().await })
    }

    fn install_update(&self) -> Fut<()> {
        let updates = self.updates.clone();
        self.spawn(async move { updates.install() })
    }

    fn skip_update(&self) -> Fut<()> {
        let updates = self.updates.clone();
        self.spawn(async move { updates.skip() })
    }

    fn shutdown(&self) {
        // Before the installer, which may not leave the time.
        self.resume.close();
        self.updates.shutdown();
    }

    fn save_playback(&self) {
        self.resume.save_now();
    }

    fn player(&self, command: PlayerCommand) -> Fut<()> {
        // Now rather than in the future: commands must keep their order.
        self.run(command);
        Box::pin(async { Ok(()) })
    }

    fn output_devices(&self) -> Fut<Vec<String>> {
        let shared = self.shared.clone();
        self.spawn(async move {
            match tokio::task::spawn_blocking(Player::output_devices).await {
                Ok(Ok(devices)) => Ok(devices.into_iter().map(|d| d.name).collect()),
                Ok(Err(e)) => Err(BackendError::new(
                    shared.playback_error(None, &e.to_string()),
                )),
                Err(e) => Err(BackendError::new(e.to_string())),
            }
        })
    }

    fn apply_settings(&self, settings: Settings) -> Fut<()> {
        let (downloads, updates) = {
            let mut current = self.settings_mut();
            if current.audio != settings.audio {
                self.player.set_audio_settings(settings.audio.clone());
            }
            let downloads = current.downloads != settings.downloads;
            let updates = current.updates != settings.updates && settings.updates.auto_check;
            *current = settings;
            (downloads, updates)
        };
        if updates {
            self.updates.settings_changed();
        }
        if !downloads {
            return Box::pin(async { Ok(()) });
        }
        let shared = self.shared.clone();
        self.spawn(async move {
            shared.download_settings_changed().await;
            Ok(())
        })
    }

    fn events(&self) -> BoxStream<'static, BackendEvent> {
        let rx = self.shared.events.subscribe();
        let shared = self.shared.clone();
        let player = self.player.clone();
        let updates = self.updates.clone();
        let resume = self.resume.clone();
        let snapshot = move || -> VecDeque<BackendEvent> {
            let mut events: Vec<_> = resume.event().into_iter().collect();
            events.extend(playback::snapshot(player.status()));
            events.push(BackendEvent::Online(shared.online.load(Ordering::Acquire)));
            events.push(BackendEvent::Downloads(shared.offline.downloads()));
            events.push(BackendEvent::Update(updates.status()));
            events.into()
        };
        let first = snapshot();
        stream::unfold(
            (rx, snapshot, first),
            |(mut rx, snapshot, mut ready)| async move {
                loop {
                    if let Some(event) = ready.pop_front() {
                        return Some((event, (rx, snapshot, ready)));
                    }
                    match rx.recv().await {
                        Ok(event) => ready.push_back(event),
                        // Too slow: what was missed is in the current state.
                        Err(broadcast::error::RecvError::Lagged(_)) => ready = snapshot(),
                        Err(broadcast::error::RecvError::Closed) => return None,
                    }
                }
            },
        )
        .boxed()
    }
}

#[cfg(test)]
mod tests;
