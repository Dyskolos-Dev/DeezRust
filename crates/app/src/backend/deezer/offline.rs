//! Downloads and the offline library, on top of dz-offline.
//!
//! - [`Fetcher`] supplies the audio of a track to the download manager;
//! - [`Offline`] owns the library and its manager, decides when downloads may run (network,
//!   metered connection, user's pause) and publishes their progress as [`Downloads`];
//! - playlists that were downloaded follow their changes on Deezer.
use super::{is_network, lock, Shared};
use crate::backend::{
    is_episode, BackendError, BackendEvent, BackendResult, DownloadAction, DownloadItem,
    DownloadKey, DownloadState, DownloadTarget, Downloads, ErrorKind, Hold, OfflineLibrary,
};
use crate::metered;
use async_trait::async_trait;
use dz_core::{Album, AudioQuality, Id, Picture, Playlist, Track};
use dz_deezer::{EncryptedSource, Session, StreamFormat, StripeCipher, StripeDecryptor};
use dz_offline::{
    ByteStream, CollectionInfo, CollectionKind, DownloadManager, DownloadedTrack, Error, Event,
    FetchError, FetchedAudio, ItemStatus, Library, LibraryConfig, ManagerConfig, QueueItem,
    QueueSnapshot, TrackFetcher,
};
#[cfg(not(windows))]
use dz_offline::{Refusal, Vault};
use dz_player::MediaSource;
use iced::futures::stream::{self, StreamExt};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;
use tokio::sync::broadcast::{self, error::RecvError};

/// Progress is published at most this often.
const PUBLISH_EVERY: Duration = Duration::from_millis(250);
/// How often to look whether the connection is metered, while something is left to download.
const METERED_EVERY: Duration = Duration::from_secs(30);
/// A download that receives nothing for this long is started again.
const STALLED: Duration = Duration::from_secs(45);
/// What dz-offline puts before the message of a [`FetchError`].
const FETCH_PREFIX: &str = "download failed: ";

// ---------------------------------------------------------------------------------------------
// Fetching

/// Gives dz-offline the audio of a track, already rid of Deezer's own encryption.
struct Fetcher(Weak<Shared>);

impl Fetcher {
    fn session(&self) -> Result<(Arc<Shared>, Session), FetchError> {
        let closing = || FetchError::transient("DeezRust is closing");
        let shared = self.0.upgrade().ok_or_else(closing)?;
        // Signed out or offline: the download waits for a session.
        let session = shared
            .current()
            .map_err(|e| FetchError::transient(e.text))?;
        Ok((shared, session))
    }
}

async fn fetch_error(shared: &Arc<Shared>, session: &Session, e: dz_deezer::Error) -> FetchError {
    let retryable = e.is_transient() || e.is_auth();
    FetchError {
        message: shared.fail(session, e).await.text,
        retryable,
    }
}

#[async_trait]
impl TrackFetcher for Fetcher {
    async fn fetch(
        &self,
        track: &Track,
        quality: AudioQuality,
    ) -> Result<FetchedAudio, FetchError> {
        let (shared, session) = self.session()?;
        match session.open_encrypted(track, quality, 0).await {
            Ok(source) => Ok(FetchedAudio {
                quality: source.quality,
                size_hint: source.len,
                stream: decrypted(source, shared.i18n().t("error.network")),
            }),
            Err(e) => Err(fetch_error(&shared, &session, e).await),
        }
    }

    async fn fetch_cover(
        &self,
        picture: &Picture,
        size: u32,
    ) -> Result<Option<Vec<u8>>, FetchError> {
        let (shared, session) = self.session()?;
        match session.fetch_picture(picture, size).await {
            Ok(bytes) => Ok(Some(bytes.to_vec())),
            Err(dz_deezer::Error::NotFound) => Ok(None),
            Err(e) => Err(fetch_error(&shared, &session, e).await),
        }
    }
}

/// The plain bytes of a file. `interrupted` is told when the connection drops on the way.
fn decrypted(source: EncryptedSource, interrupted: &'static str) -> ByteStream {
    struct Reading {
        decryptor: StripeDecryptor,
        source: EncryptedSource,
        received: u64,
    }
    let cipher = source.key.as_ref().map(StripeCipher::new);
    let start = Reading {
        decryptor: StripeDecryptor::new(cipher, 0),
        source,
        received: 0,
    };
    stream::unfold(Some(start), move |reading| async move {
        let mut r = reading?;
        let failed = || Some((Err(FetchError::transient(interrupted)), None));
        let mut out = Vec::new();
        while out.is_empty() {
            let Ok(next) = tokio::time::timeout(STALLED, r.source.next_chunk()).await else {
                return failed();
            };
            match next {
                Some(Ok(bytes)) => {
                    r.received += bytes.len() as u64;
                    r.decryptor.push(&bytes, &mut out);
                }
                Some(Err(e)) => {
                    tracing::debug!("download interrupted: {e}");
                    return failed();
                }
                None if r.source.len.is_some_and(|len| r.received < len) => return failed(),
                None => {
                    r.decryptor.finish(&mut out);
                    return (!out.is_empty()).then_some((Ok(out), None));
                }
            }
        }
        Some((Ok(out), Some(r)))
    })
    .boxed()
}

// ---------------------------------------------------------------------------------------------
// The service

pub struct Offline {
    key_path: PathBuf,
    /// The keyring that protects the key, and why it last refused.
    #[cfg(not(windows))]
    vault: Vault,
    #[cfg(not(windows))]
    refusal: Mutex<Option<Refusal>>,
    /// Held while the library opens.
    opening: Mutex<()>,
    /// `None` while the folder of the library cannot be used (an unplugged disk…).
    manager: RwLock<Option<DownloadManager>>,
    /// Why, in the user's words.
    problem: Mutex<String>,
    paused_by_user: AtomicBool,
    metered: AtomicBool,
    hold: Mutex<Option<Hold>>,
    stored: Mutex<Stored>,
    /// What was last published.
    downloads: Mutex<Downloads>,
}

/// What the library holds, read again only when it changes.
#[derive(Default)]
struct Stored {
    collections: Vec<CollectionInfo>,
    tracks: Vec<DownloadedTrack>,
    used_bytes: u64,
    /// The artists of an album, the author of a playlist.
    subtitles: HashMap<DownloadKey, String>,
}

impl Offline {
    /// `key_path`: where the key that encrypts the library lives.
    pub fn new(key_path: PathBuf) -> Self {
        Self {
            key_path,
            #[cfg(not(windows))]
            vault: Vault::none(),
            #[cfg(not(windows))]
            refusal: Mutex::new(None),
            opening: Mutex::new(()),
            manager: RwLock::new(None),
            problem: Mutex::new(String::new()),
            paused_by_user: AtomicBool::new(false),
            metered: AtomicBool::new(false),
            hold: Mutex::new(None),
            stored: Mutex::new(Stored::default()),
            downloads: Mutex::new(Downloads::default()),
        }
    }

    #[cfg(not(windows))]
    pub fn with_vault(self, vault: Vault) -> Self {
        Self { vault, ..self }
    }

    /// Opening the library may wait for a keyring.
    fn can_wait(&self) -> bool {
        #[cfg(windows)]
        return false;
        #[cfg(not(windows))]
        self.vault.can_wait()
    }

    pub fn downloads(&self) -> Downloads {
        lock(&self.downloads).clone()
    }

    fn manager(&self) -> Option<DownloadManager> {
        let manager = self.manager.read().unwrap_or_else(|e| e.into_inner());
        manager.clone()
    }

    fn library(&self) -> Option<Library> {
        self.manager().map(|m| m.library().clone())
    }

    /// The downloaded copy of a track, for the player.
    pub fn source(&self, id: Id) -> Option<(MediaSource, AudioQuality)> {
        let library = self.library()?;
        let quality = library.downloaded_track(id).ok()??.quality;
        match library.open(id) {
            Ok(reader) => {
                let len = reader.len();
                let mut source = MediaSource::new(reader).with_byte_len(len);
                if let Some(hint) = StreamFormat::from_quality(quality).extension() {
                    source = source.with_hint(hint);
                }
                Some((source, quality))
            }
            Err(e) => {
                tracing::warn!("the download of track {id} is unusable: {e}");
                None
            }
        }
    }

    pub fn cover(&self, picture: &Picture) -> Option<Vec<u8>> {
        self.library()?.cover_bytes(picture)
    }

    /// The downloaded copy of an album, with the tracks it has.
    pub fn album(&self, id: Id) -> Option<Album> {
        self.library()?.offline_album(id).ok()?
    }

    pub fn playlist(&self, id: Id) -> Option<Playlist> {
        self.library()?.offline_playlist(id).ok()?
    }

    pub fn contents(&self) -> OfflineLibrary {
        let Some(library) = self.library() else {
            return OfflineLibrary::default();
        };
        let tracks = library.tracks().unwrap_or_default();
        let collections = library.collections(None).unwrap_or_default();
        let ids = |kind| {
            let of_kind = collections.iter().filter(move |c| c.kind == kind);
            // Nothing of it has come down yet.
            of_kind.filter(|c| c.downloaded_tracks > 0).map(|c| c.id)
        };
        OfflineLibrary {
            tracks: tracks.into_iter().map(|t| t.track).collect(),
            albums: ids(CollectionKind::Album)
                .filter_map(|id| library.offline_album(id).ok()?)
                .collect(),
            playlists: ids(CollectionKind::Playlist)
                .filter_map(|id| library.offline_playlist(id).ok()?)
                .collect(),
        }
    }
}

fn kind_of(key: DownloadKey) -> Option<(CollectionKind, Id)> {
    match key {
        DownloadKey::Track(_) => None,
        DownloadKey::Album(id) => Some((CollectionKind::Album, id)),
        DownloadKey::Playlist(id) => Some((CollectionKind::Playlist, id)),
    }
}

fn key_of(info: &CollectionInfo) -> DownloadKey {
    match info.kind {
        CollectionKind::Album => DownloadKey::Album(info.id),
        CollectionKind::Playlist => DownloadKey::Playlist(info.id),
    }
}

/// Everything below runs on the backend's runtime; what reads the disk, on its blocking threads.
impl Shared {
    fn offline_root(&self) -> PathBuf {
        let settings = self.settings.read().unwrap_or_else(|e| e.into_inner());
        LibraryConfig::from_settings(&settings.downloads).root
    }

    fn download_quality(&self) -> AudioQuality {
        let settings = self.settings.read().unwrap_or_else(|e| e.into_inner());
        settings.audio.download_quality
    }

    /// Opens the library in `root`. Needs the runtime.
    pub fn open_library(self: &Arc<Self>, root: PathBuf) -> Result<(), Error> {
        let _opening = lock(&self.offline.opening);
        // It was already opening.
        if self.offline.library().is_some_and(|l| l.root() == root) {
            return Ok(());
        }
        let opened = self.load_library(root);
        #[cfg(not(windows))]
        {
            *lock(&self.offline.refusal) = match &opened {
                Err(Error::Keyring(refusal)) => Some(refusal.clone()),
                _ => None,
            };
        }
        if let Err(e) = &opened {
            let text = self.offline_error(e).text;
            lock(&self.offline.problem).clone_from(&text);
        }
        opened
    }

    fn load_library(self: &Arc<Self>, root: PathBuf) -> Result<(), Error> {
        let downloads = {
            let settings = self.settings.read().unwrap_or_else(|e| e.into_inner());
            settings.downloads.clone()
        };
        let library = Library::load(&LibraryConfig {
            root,
            key_path: self.offline.key_path.clone(),
            max_size_mb: downloads.max_size_mb,
            #[cfg(not(windows))]
            vault: self.offline.vault.clone(),
        })?;
        let fetcher = Arc::new(Fetcher(Arc::downgrade(self)));
        let config = ManagerConfig::from_settings(&downloads);
        let manager = DownloadManager::new(library, fetcher, config)?;
        // Until there is a session.
        manager.pause_all();
        *lock(&self.offline.hold) = Some(Hold::Offline);
        tokio::spawn(follow(Arc::downgrade(self), manager.subscribe()));
        let slot = &self.offline.manager;
        *slot.write().unwrap_or_else(|e| e.into_inner()) = Some(manager);
        self.update_hold();
        self.publish_downloads(true);
        Ok(())
    }

    /// Opens the library of the settings at start, in the background when there is a keyring to
    /// wait for. The app works without it.
    pub fn start_offline(self: &Arc<Self>) {
        let shared = self.clone();
        let open = move || match shared.open_library(shared.offline_root()) {
            // The session may have opened first.
            Ok(()) if shared.current().is_ok() => shared.downloads_back_online(),
            Ok(()) => {}
            Err(e) => {
                tracing::warn!("no offline library: {e}");
                shared.emit(BackendEvent::Error(shared.offline_error(&e).text));
            }
        };
        if self.offline.can_wait() {
            tokio::task::spawn_blocking(open);
        } else {
            open();
        }
        tokio::spawn(watch_metered(Arc::downgrade(self)));
    }

    /// The downloads, for something the user asks: a keyring that kept the library closed is
    /// asked once more.
    async fn downloads_manager(self: &Arc<Self>) -> BackendResult<DownloadManager> {
        let ready = self.offline.manager();
        #[cfg(not(windows))]
        let ready = if ready.is_none() && lock(&self.offline.refusal).is_some() {
            self.offline.vault.ask_again();
            let shared = self.clone();
            let open = move || shared.open_library(shared.offline_root());
            let _ = tokio::task::spawn_blocking(open).await;
            self.offline.manager()
        } else {
            ready
        };
        ready.ok_or_else(|| BackendError::new(lock(&self.offline.problem).clone()))
    }

    fn offline_error(&self, e: &Error) -> BackendError {
        let i18n = self.i18n();
        BackendError::new(match e {
            Error::LimitReached { limit, .. } => {
                let limit = format!("{:.1}", *limit as f64 / 1e9);
                i18n.tf("error.offline_full", &[("limit", &limit)])
            }
            Error::Unavailable(_) => i18n.t("error.not_available").to_owned(),
            Error::Fetch(e) => e.message.clone(),
            #[cfg(not(windows))]
            Error::Keyring(refusal) if refusal.is_temporary() => {
                i18n.t("error.offline_locked").to_owned()
            }
            #[cfg(not(windows))]
            Error::Keyring(_) => i18n.t("error.offline_key_gone").to_owned(),
            Error::InvalidDestination(_) => i18n.t("error.offline_folder").to_owned(),
            e => i18n.tf("error.offline", &[("error", &e.to_string())]),
        })
    }

    /// Runs what reads or writes the library away from the async threads.
    async fn on_library<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Shared, &DownloadManager) -> Result<T, Error> + Send + 'static,
    ) -> BackendResult<T> {
        let manager = self.downloads_manager().await?;
        let shared = self.clone();
        let done = tokio::task::spawn_blocking(move || {
            let result = f(&shared, &manager);
            shared.publish_downloads(true);
            result.map_err(|e| shared.offline_error(&e))
        });
        done.await
            .unwrap_or_else(|e| Err(BackendError::new(e.to_string())))
    }

    // ---- when downloads may run ----

    /// Pauses the downloads or lets them go on, as the state of things asks.
    pub fn update_hold(&self) {
        let offline = &self.offline;
        let on_metered = {
            let settings = self.settings.read().unwrap_or_else(|e| e.into_inner());
            settings.downloads.on_metered
        };
        let mut current = lock(&offline.hold);
        let hold = if offline.paused_by_user.load(Ordering::Acquire) {
            Some(Hold::User)
        } else if !self.online.load(Ordering::Acquire) || self.current().is_err() {
            Some(Hold::Offline)
        } else if !on_metered && offline.metered.load(Ordering::Acquire) {
            Some(Hold::Metered)
        } else {
            None
        };
        if *current == hold {
            return;
        }
        *current = hold;
        // Their events publish the change.
        match (offline.manager(), hold) {
            (Some(manager), Some(_)) => manager.pause_all(),
            (Some(manager), None) => manager.resume_all(),
            (None, _) => {}
        }
    }

    /// The answer of Deezer, or the downloaded copy when Deezer cannot be reached.
    pub async fn or_downloaded<T: Send + 'static>(
        self: &Arc<Self>,
        answer: BackendResult<T>,
        copy: impl FnOnce(&Offline) -> Option<T> + Send + 'static,
    ) -> BackendResult<T> {
        let error = match answer {
            Err(e) if e.kind == ErrorKind::Network => e,
            answer => return answer,
        };
        let shared = self.clone();
        let copy = tokio::task::spawn_blocking(move || copy(&shared.offline)).await;
        copy.ok().flatten().ok_or(error)
    }

    pub async fn download_settings_changed(self: &Arc<Self>) {
        let downloads = {
            let settings = self.settings.read().unwrap_or_else(|e| e.into_inner());
            settings.downloads.clone()
        };
        if let Some(manager) = self.offline.manager() {
            manager.apply_settings(&downloads);
        }
        self.look_if_metered().await;
    }

    pub fn pause_downloads(&self, paused: bool) {
        let by_user = &self.offline.paused_by_user;
        by_user.store(paused, Ordering::Release);
        self.update_hold();
    }

    async fn look_if_metered(&self) {
        let metered = tokio::task::spawn_blocking(metered::is_metered).await;
        let metered = metered.unwrap_or(false);
        self.offline.metered.store(metered, Ordering::Release);
        self.update_hold();
    }

    /// There is a session and a network: what failed for want of one is tried again, and
    /// downloaded playlists catch up with Deezer.
    pub fn downloads_back_online(self: &Arc<Self>) {
        self.update_hold();
        if let Some(manager) = self.offline.manager() {
            manager.retry_failed();
        }
        let shared = self.clone();
        tokio::spawn(async move {
            let playlists = shared.offline.library().and_then(|l| l.playlists().ok());
            for playlist in playlists.unwrap_or_default() {
                let Ok(session) = shared.current() else {
                    return;
                };
                match session.playlist_full(playlist.id).await {
                    Ok(current) => shared.sync_playlist(current).await,
                    Err(e) if is_network(&e) => return,
                    Err(e) => tracing::debug!("playlist {} not synced: {e}", playlist.id),
                }
            }
        });
    }

    /// Brings the downloaded copy of a playlist up to date, if there is one.
    pub async fn sync_playlist(self: &Arc<Self>, playlist: Playlist) {
        let Some(library) = self.offline.library() else {
            return;
        };
        let Ok(Some(copy)) = library.collection(CollectionKind::Playlist, playlist.id) else {
            return;
        };
        // An answer without its tracks would delete everything.
        let incomplete = playlist.tracks.is_empty() && playlist.track_count > 0;
        let ids: Vec<Id> = playlist.tracks.iter().map(|t| t.id).collect();
        if incomplete || copy.track_ids == ids {
            return;
        }
        let quality = self.download_quality();
        let synced = self.on_library(move |_, manager| manager.sync_playlist(&playlist, quality));
        if let Err(e) = synced.await {
            tracing::warn!("a downloaded playlist is not up to date: {}", e.text);
        }
    }

    // ---- what the UI asks ----

    pub async fn download(self: &Arc<Self>, target: DownloadTarget) -> BackendResult<()> {
        // Cards and search results come without their tracks.
        let target = match target {
            DownloadTarget::Album(a) if a.tracks.is_empty() => {
                let full = self.ask(move |s| async move { s.album(a.id).await });
                DownloadTarget::Album(full.await?)
            }
            DownloadTarget::Playlist(p) if p.tracks.is_empty() => {
                let full = self.ask(move |s| async move { s.playlist_full(p.id).await });
                DownloadTarget::Playlist(full.await?)
            }
            target => target,
        };
        let quality = self.download_quality();
        self.on_library(move |_, manager| match target {
            DownloadTarget::Track(t) if is_episode(&t) => Err(Error::Unavailable(t.id)),
            DownloadTarget::Track(t) => manager.download_track(t, quality),
            DownloadTarget::Album(a) => manager.download_album(&a, quality).map(drop),
            DownloadTarget::Playlist(p) => manager.download_playlist(&p, quality).map(drop),
        })
        .await?;
        self.look_if_metered().await;
        Ok(())
    }

    pub async fn change_download(
        self: &Arc<Self>,
        key: DownloadKey,
        action: DownloadAction,
    ) -> BackendResult<()> {
        let up_to_date = match action {
            DownloadAction::Sync => false,
            _ => self.on_library(move |_, m| change(m, key, action)).await?,
        };
        if up_to_date {
            return Ok(());
        }
        // The tracks to download are Deezer's to tell.
        let target = match key {
            DownloadKey::Track(_) => return Ok(()),
            DownloadKey::Album(id) => DownloadTarget::Album(Album {
                id,
                ..Album::default()
            }),
            DownloadKey::Playlist(id) => DownloadTarget::Playlist(Playlist {
                id,
                ..Playlist::default()
            }),
        };
        self.download(target).await
    }

    pub async fn clear_library(self: &Arc<Self>) -> BackendResult<()> {
        // Nothing can read what it holds any more: a new key makes it start over.
        #[cfg(not(windows))]
        if *lock(&self.offline.refusal) == Some(Refusal::KeyGone) {
            if let Err(e) = std::fs::remove_file(&self.offline.key_path) {
                tracing::warn!("cannot remove the key of the offline library: {e}");
            }
        }
        self.on_library(|_, manager| {
            manager.cancel_all()?;
            for c in manager.library().collections(None)? {
                manager.delete_collection(c.kind, c.id)?;
            }
            for t in manager.library().tracks()? {
                manager.delete_track(t.track.id)?;
            }
            Ok(())
        })
        .await
    }

    pub async fn move_library(self: &Arc<Self>, folder: Option<PathBuf>) -> BackendResult<()> {
        let root = folder.unwrap_or_else(dz_core::paths::offline_dir);
        let moved = match self.offline.manager() {
            Some(manager) => manager.move_library(root).await,
            None => {
                let shared = self.clone();
                let open = move || shared.open_library(root);
                match tokio::task::spawn_blocking(open).await {
                    Ok(opened) => opened,
                    Err(e) => return Err(BackendError::new(e.to_string())),
                }
            }
        };
        moved.map_err(|e| self.offline_error(&e))
    }

    // ---- progress ----

    /// Tells the UI where the downloads are; `changed`: the library itself is different.
    fn publish_downloads(&self, changed: bool) {
        let offline = &self.offline;
        let Some(manager) = offline.manager() else {
            return;
        };
        // Held until it is sent, so that an older state never follows a newer one.
        let mut stored = lock(&offline.stored);
        if changed {
            if let Err(e) = stored.read(manager.library()) {
                tracing::warn!("cannot read the offline library: {e}");
            }
        }
        let hold = *lock(&offline.hold);
        let downloads = stored.downloads(&manager.snapshot(), hold);
        let mut published = lock(&offline.downloads);
        if *published != downloads {
            published.clone_from(&downloads);
            self.emit(BackendEvent::Downloads(downloads));
        }
    }
}

/// Applies `action` to the queue and the library. Returns false when the collection must also be
/// compared with Deezer's, because it misses tracks that nothing will download.
fn change(
    manager: &DownloadManager,
    key: DownloadKey,
    action: DownloadAction,
) -> Result<bool, Error> {
    let library = manager.library();
    let members: HashSet<Id> = match (key, kind_of(key)) {
        (DownloadKey::Track(id), _) => [id].into(),
        (_, Some((kind, id))) => {
            let info = library.collection(kind, id)?;
            info.map(|c| c.track_ids.into_iter().collect())
                .unwrap_or_default()
        }
        (_, None) => HashSet::new(),
    };
    let queued = || {
        let items = manager.snapshot().items.into_iter();
        items.filter(|q| members.contains(&q.track.id))
    };
    match action {
        DownloadAction::Pause => {
            for q in queued().filter(|q| q.status != ItemStatus::Failed) {
                // Finished meanwhile: nothing to pause.
                let _ = manager.pause(q.track.id);
            }
        }
        DownloadAction::Resume => {
            let mut resumed = false;
            for q in queued() {
                resumed |= manager.resume(q.track.id).is_ok();
            }
            return Ok(resumed || kind_of(key).is_none());
        }
        DownloadAction::Cancel => match (key, kind_of(key)) {
            (_, Some((kind, id))) => {
                manager.cancel_collection(kind, id)?;
                let left = library.collection(kind, id)?;
                if left.is_some_and(|c| c.downloaded_tracks == 0) {
                    manager.delete_collection(kind, id)?;
                }
            }
            (DownloadKey::Track(id), _) => {
                manager.cancel(id)?;
            }
            _ => {}
        },
        DownloadAction::Remove => match (key, kind_of(key)) {
            (_, Some((kind, id))) => {
                manager.delete_collection(kind, id)?;
            }
            (DownloadKey::Track(id), _) => {
                manager.delete_track(id)?;
            }
            _ => {}
        },
        DownloadAction::Sync => return Ok(false),
    }
    Ok(true)
}

/// Publishes the progress of the downloads as long as their manager lives.
async fn follow(shared: Weak<Shared>, mut events: broadcast::Receiver<Event>) {
    /// Whether the library changed; `None` at the end.
    fn changed(event: Result<Event, RecvError>) -> Option<bool> {
        match event {
            Ok(Event::TrackProgress { .. } | Event::TrackStarted { .. }) => Some(false),
            Ok(_) | Err(RecvError::Lagged(_)) => Some(true),
            Err(RecvError::Closed) => None,
        }
    }
    while let Some(mut full) = changed(events.recv().await) {
        let until = tokio::time::Instant::now() + PUBLISH_EVERY;
        while let Ok(event) = tokio::time::timeout_at(until, events.recv()).await {
            match changed(event) {
                Some(more) => full |= more,
                None => return,
            }
        }
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let published = tokio::task::spawn_blocking(move || shared.publish_downloads(full));
        if let Err(e) = published.await {
            tracing::warn!("download progress lost: {e}");
        }
    }
}

async fn watch_metered(shared: Weak<Shared>) {
    while let Some(shared) = shared.upgrade() {
        let left = shared.offline.manager().map(|m| m.snapshot().items);
        if left.is_some_and(|items| !items.is_empty()) {
            shared.look_if_metered().await;
        }
        drop(shared);
        tokio::time::sleep(METERED_EVERY).await;
    }
}

impl Stored {
    fn read(&mut self, library: &Library) -> Result<(), Error> {
        self.collections = library.collections(None)?;
        self.tracks = library.tracks()?;
        self.used_bytes = library.total_size()?;
        for info in &self.collections {
            let key = key_of(info);
            if self.subtitles.contains_key(&key) {
                continue;
            }
            let subtitle = match info.kind {
                CollectionKind::Album => library.offline_album(info.id)?.map(|a| {
                    let names: Vec<_> = a.artists.iter().map(|a| a.name.as_str()).collect();
                    names.join(", ")
                }),
                CollectionKind::Playlist => library
                    .offline_playlist(info.id)?
                    .and_then(|p| p.creator.map(|c| c.name)),
            };
            self.subtitles.insert(key, subtitle.unwrap_or_default());
        }
        Ok(())
    }

    /// The library and the queue as the UI shows them: one entry per album or playlist, and one
    /// for each track that belongs to none.
    fn downloads(&self, queue: &QueueSnapshot, hold: Option<Hold>) -> Downloads {
        let stored: HashSet<Id> = self.tracks.iter().map(|t| t.track.id).collect();
        // A track that has just been stored may still be in the snapshot of the queue.
        let queued: HashMap<Id, &QueueItem> = queue
            .items
            .iter()
            .filter(|q| !stored.contains(&q.track.id))
            .map(|q| (q.track.id, q))
            .collect();
        let grouped: HashSet<Id> = self
            .collections
            .iter()
            .flat_map(|c| c.track_ids.iter().copied())
            .collect();

        let mut items: Vec<(i64, DownloadItem)> = Vec::new();
        for c in &self.collections {
            let key = key_of(c);
            let left: Vec<&QueueItem> = c
                .track_ids
                .iter()
                .filter_map(|id| queued.get(id).copied())
                .collect();
            let done = c.track_ids.iter().filter(|id| stored.contains(id)).count();
            let total = c.track_ids.len();
            let partly: f32 = left.iter().map(|q| fraction(q)).sum();
            let item = DownloadItem {
                key,
                title: c.title.clone(),
                subtitle: self.subtitles.get(&key).cloned().unwrap_or_default(),
                picture: c.picture.clone(),
                tracks_total: total as u32,
                tracks_done: done as u32,
                progress: ((done as f32 + partly) / total.max(1) as f32).min(1.0),
                size_bytes: c.size_bytes,
                state: state(&left, done >= total),
            };
            items.push((c.created_at, item));
        }
        let alone = |track: &Track, size_bytes, progress, state| DownloadItem {
            key: DownloadKey::Track(track.id),
            title: track.title.clone(),
            subtitle: track.artist_names(),
            picture: track.album.cover.clone(),
            tracks_total: 1,
            tracks_done: u32::from(state == DownloadState::Done),
            progress,
            size_bytes,
            state,
        };
        for t in &self.tracks {
            if !grouped.contains(&t.track.id) {
                let item = alone(&t.track, t.size_bytes, 1.0, DownloadState::Done);
                items.push((t.downloaded_at, item));
            }
        }
        for q in queue.items.iter().rev() {
            let id = q.track.id;
            if queued.contains_key(&id) && !grouped.contains(&id) {
                items.push((
                    i64::MAX,
                    alone(&q.track, 0, fraction(q), state(&[q], false)),
                ));
            }
        }
        items.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let waiting = |q: &&&QueueItem| q.status != ItemStatus::Failed;
        Downloads {
            items: items.into_iter().map(|(_, item)| item).collect(),
            hold,
            used_bytes: self.used_bytes,
            pending: Arc::new(
                queued
                    .values()
                    .filter(waiting)
                    .map(|q| q.track.id)
                    .collect(),
            ),
            tracks: Arc::new(stored),
        }
    }
}

/// How much of a track is there, 0.0..=1.0.
fn fraction(q: &QueueItem) -> f32 {
    match q.total_bytes {
        Some(total) if total > 0 => (q.bytes as f32 / total as f32).min(1.0),
        _ => 0.0,
    }
}

/// The state of a download from what is left of it in the queue.
fn state(left: &[&QueueItem], complete: bool) -> DownloadState {
    let any = |status| left.iter().any(|q| q.status == status);
    if any(ItemStatus::Downloading) {
        return DownloadState::Downloading;
    }
    if any(ItemStatus::Queued) || any(ItemStatus::Waiting) {
        return DownloadState::Queued;
    }
    if any(ItemStatus::Paused) {
        return DownloadState::Paused;
    }
    if let Some(failed) = left.iter().find(|q| q.status == ItemStatus::Failed) {
        let error = failed.error.as_deref().unwrap_or_default();
        let error = error.strip_prefix(FETCH_PREFIX).unwrap_or(error);
        return DownloadState::Failed(error.to_owned());
    }
    if complete {
        DownloadState::Done
    } else {
        DownloadState::Partial
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: Id) -> Track {
        Track {
            id,
            title: format!("Track {id}"),
            ..Track::default()
        }
    }

    fn stored(id: Id, downloaded_at: i64) -> DownloadedTrack {
        DownloadedTrack {
            track: track(id),
            quality: AudioQuality::Mp3_320,
            size_bytes: 10,
            downloaded_at,
            explicit: false,
            file: PathBuf::new(),
        }
    }

    fn queued(id: Id, status: ItemStatus, bytes: u64) -> QueueItem {
        QueueItem {
            track: track(id),
            quality: AudioQuality::Mp3_320,
            status,
            attempts: 0,
            bytes,
            total_bytes: Some(100),
            error: Some(format!("{FETCH_PREFIX}gone")),
        }
    }

    fn album(id: Id, track_ids: &[Id], created_at: i64) -> CollectionInfo {
        CollectionInfo {
            kind: CollectionKind::Album,
            id,
            title: format!("Album {id}"),
            picture: Picture::default(),
            quality: AudioQuality::Mp3_320,
            track_ids: track_ids.to_vec(),
            downloaded_tracks: 0,
            failed_tracks: 0,
            size_bytes: 0,
            created_at,
            synced_at: 0,
        }
    }

    #[test]
    fn tracks_are_grouped_under_their_album_and_the_latest_come_first() {
        let library = Stored {
            collections: vec![album(1, &[10, 11, 12, 13], 5), album(2, &[20], 9)],
            tracks: vec![stored(10, 6), stored(20, 9), stored(30, 7)],
            ..Stored::default()
        };
        let queue = QueueSnapshot {
            paused: false,
            items: vec![
                queued(11, ItemStatus::Downloading, 50),
                queued(12, ItemStatus::Queued, 0),
                queued(40, ItemStatus::Failed, 0),
                // Stored since: the library is right.
                queued(20, ItemStatus::Downloading, 99),
            ],
        };
        let d = library.downloads(&queue, None);
        let shown: Vec<_> = d.items.iter().map(|i| (i.key, i.state.clone())).collect();
        assert_eq!(
            shown,
            [
                (DownloadKey::Track(40), DownloadState::Failed("gone".into())),
                (DownloadKey::Album(2), DownloadState::Done),
                (DownloadKey::Track(30), DownloadState::Done),
                (DownloadKey::Album(1), DownloadState::Downloading),
            ]
        );
        let running = d.get(DownloadKey::Album(1)).unwrap();
        assert_eq!((running.tracks_done, running.tracks_total), (1, 4));
        assert!((running.progress - 1.5 / 4.0).abs() < 1e-6);
        assert_eq!(*d.tracks, HashSet::from([10, 20, 30]));
        assert_eq!(*d.pending, HashSet::from([11, 12]));
    }

    #[test]
    fn a_download_is_as_lively_as_its_liveliest_track() {
        let q = |status| queued(1, status, 0);
        let (run, wait, pause, fail) = (
            q(ItemStatus::Downloading),
            q(ItemStatus::Waiting),
            q(ItemStatus::Paused),
            q(ItemStatus::Failed),
        );
        assert_eq!(
            state(&[&fail, &pause, &run], false),
            DownloadState::Downloading
        );
        assert_eq!(state(&[&fail, &pause, &wait], false), DownloadState::Queued);
        assert_eq!(state(&[&fail, &pause], false), DownloadState::Paused);
        assert_eq!(state(&[], true), DownloadState::Done);
        assert_eq!(state(&[], false), DownloadState::Partial);
    }
}
