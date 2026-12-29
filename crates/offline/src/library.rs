//! The offline library: encrypted files on disk + the SQLite index, with the operations the UI
//! needs (list, open, delete, size, move). Downloading is the job of the
//! [`DownloadManager`](crate::DownloadManager).
use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::{Aes256Gcm, KeyInit};
use dz_core::settings::Downloads;
use dz_core::{Album, AudioQuality, Id, Picture, Playlist, Track};

use crate::error::{Error, Result};
use crate::format::EncryptedReader;
use crate::index::{CollectionRow, Index, TrackRow, INDEX_FILE};
use crate::keystore;

pub use crate::index::CollectionKind;

const MB: u64 = 1024 * 1024;
const TRACKS_DIR: &str = "tracks";
const COVERS_DIR: &str = "covers";
const TMP_DIR: &str = "tmp";
const TRACK_EXT: &str = "dzo";

/// A decrypting `Read + Seek + Send` over a downloaded track: the player reads it like a stream.
pub type OfflineReader = EncryptedReader<File>;

#[derive(Debug, Clone)]
pub struct LibraryConfig {
    /// Folder of the library (`Downloads::folder`, or the default offline folder).
    pub root: PathBuf,
    /// Where the encryption key lives. Keep it outside `root`.
    pub key_path: PathBuf,
    /// Size limit in MB, 0 = unlimited.
    pub max_size_mb: u64,
    /// The keyring that protects the encryption key.
    #[cfg(not(windows))]
    pub vault: crate::Vault,
}

impl LibraryConfig {
    /// A library whose key is in a plain file (on Windows, DPAPI protects it all the same).
    pub fn new(root: impl Into<PathBuf>, key_path: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            key_path: key_path.into(),
            max_size_mb: 0,
            #[cfg(not(windows))]
            vault: crate::Vault::none(),
        }
    }

    /// The app's configuration: folder and limit from the settings, key in the config folder.
    pub fn from_settings(downloads: &Downloads) -> Self {
        Self {
            root: downloads
                .folder
                .clone()
                .unwrap_or_else(dz_core::paths::offline_dir),
            key_path: dz_core::paths::config_dir().join("offline.key"),
            max_size_mb: downloads.max_size_mb,
            #[cfg(not(windows))]
            vault: crate::Vault::system(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DownloadedTrack {
    pub track: Track,
    /// The quality actually downloaded.
    pub quality: AudioQuality,
    /// Size on disk (encrypted).
    pub size_bytes: u64,
    /// Unix seconds.
    pub downloaded_at: i64,
    /// Asked for on its own (and not only as part of an album or playlist).
    pub explicit: bool,
    /// The encrypted file. Only readable through [`Library::open`].
    pub file: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CollectionInfo {
    pub kind: CollectionKind,
    pub id: Id,
    pub title: String,
    pub picture: Picture,
    pub quality: AudioQuality,
    /// Every track the album/playlist held at the last sync, in order.
    pub track_ids: Vec<Id>,
    pub downloaded_tracks: usize,
    pub failed_tracks: usize,
    pub size_bytes: u64,
    pub created_at: i64,
    pub synced_at: i64,
}

impl CollectionInfo {
    pub fn is_complete(&self) -> bool {
        self.downloaded_tracks == self.track_ids.len()
    }
}

pub(crate) struct State {
    pub root: PathBuf,
    pub index: Index,
}

impl State {
    pub fn abs(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn tmp_dir(&self) -> PathBuf {
        self.root.join(TMP_DIR)
    }

    pub fn used_bytes(&self) -> Result<u64> {
        Ok(self.index.tracks_bytes()? + dir_size(&self.root.join(COVERS_DIR)))
    }

    /// Deletes a downloaded track: row and file. A file that cannot be removed now (the player
    /// has it open on Windows) is swept at the next start.
    pub fn purge_track(&self, id: Id) -> Result<bool> {
        let Some(row) = self.index.track(id)? else {
            return Ok(false);
        };
        self.index.delete_track(id)?;
        remove_file_quiet(&self.abs(&row.path));
        Ok(true)
    }

    /// Drops tracks that no collection holds any more and were not asked for directly.
    pub fn purge_orphans(&self) -> Result<Vec<Id>> {
        let orphans = self.index.orphan_tracks()?;
        for id in &orphans {
            self.purge_track(*id)?;
        }
        Ok(orphans)
    }

    /// Removes cached pictures nothing refers to any more.
    pub fn gc_covers(&self) -> Result<()> {
        let mut wanted = HashSet::new();
        for t in self.index.tracks()? {
            wanted.extend(track_pictures(&t.track).iter().filter_map(cover_file_name));
        }
        for c in self.index.collections(None)? {
            wanted.extend(cover_file_name(&c.picture));
        }
        if let Ok(dir) = fs::read_dir(self.root.join(COVERS_DIR)) {
            for entry in dir.flatten() {
                if !wanted.contains(entry.file_name().to_string_lossy().as_ref()) {
                    remove_file_quiet(&entry.path());
                }
            }
        }
        Ok(())
    }

    pub fn collection_info(&self, row: CollectionRow) -> Result<CollectionInfo> {
        let track_ids = self.index.members(row.kind, row.id)?;
        let (_, downloaded, failed) = self.index.collection_counts(row.kind, row.id)?;
        Ok(CollectionInfo {
            kind: row.kind,
            id: row.id,
            title: row.title,
            picture: row.picture,
            quality: row.quality,
            track_ids,
            downloaded_tracks: downloaded,
            failed_tracks: failed,
            size_bytes: self.index.collection_bytes(row.kind, row.id)?,
            created_at: row.created_at,
            synced_at: row.synced_at,
        })
    }

    fn downloaded(&self, row: TrackRow) -> DownloadedTrack {
        DownloadedTrack {
            file: self.abs(&row.path),
            track: row.track,
            quality: row.quality,
            size_bytes: row.size,
            downloaded_at: row.downloaded_at,
            explicit: row.explicit,
        }
    }
}

/// Pictures worth caching for a track: its album cover and its first artist.
pub(crate) fn track_pictures(t: &Track) -> Vec<Picture> {
    let mut v = vec![t.album.cover.clone()];
    v.extend(t.artists.first().map(|a| a.picture.clone()));
    v
}

fn safe_part(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// File name of a cached picture. `None` for an empty picture or one whose id could escape the folder.
pub(crate) fn cover_file_name(p: &Picture) -> Option<String> {
    (safe_part(&p.md5) && safe_part(&p.kind)).then(|| format!("{}-{}.jpg", p.kind, p.md5))
}

fn remove_file_quiet(path: &Path) {
    if let Err(e) = fs::remove_file(path) {
        if e.kind() != io::ErrorKind::NotFound {
            tracing::warn!("could not remove {}: {e}", path.display());
        }
    }
}

fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.metadata().ok())
                .filter(|m| m.is_file())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn make_dirs(root: &Path) -> io::Result<()> {
    for d in [TRACKS_DIR, COVERS_DIR, TMP_DIR] {
        fs::create_dir_all(root.join(d))?;
    }
    Ok(())
}

fn copy_dir_files(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

struct Inner {
    state: Mutex<State>,
    cipher: Aes256Gcm,
    max_bytes: AtomicU64,
}

/// Cheap to clone: all clones share the same library.
#[derive(Clone)]
pub struct Library {
    inner: Arc<Inner>,
}

impl Library {
    /// Opens (creating it when needed) the library described by `config`.
    ///
    /// Also repairs what a crash can leave behind: half-written downloads, files the index does
    /// not know and index entries whose file is gone. If the encryption key had to be regenerated
    /// (key file lost, or unreadable by this Windows user) the files sealed with the old key are
    /// unreadable and are dropped from the library.
    ///
    /// A key that is in a keyring is never regenerated while the library holds something: this
    /// fails with `Error::Keyring` instead, and may wait for the user to unlock the keyring.
    pub fn load(config: &LibraryConfig) -> Result<Self> {
        make_dirs(&config.root)?;
        let index = Index::open(&config.root.join(INDEX_FILE))?;
        #[cfg(windows)]
        let key = keystore::load_or_create(&config.key_path)?;
        #[cfg(not(windows))]
        let key = {
            let in_use = !index.tracks()?.is_empty();
            keystore::load_or_create(&config.key_path, &config.vault, in_use)?
        };
        let state = State {
            root: config.root.clone(),
            index,
        };

        if key.created {
            let stale = state.index.tracks()?;
            if !stale.is_empty() {
                tracing::warn!(
                    "encryption key was regenerated: dropping {} unreadable downloads",
                    stale.len()
                );
                for t in stale {
                    state.purge_track(t.track.id)?;
                }
            }
        }
        // Partial downloads are never resumed byte-wise: the queue restarts them.
        if let Ok(rd) = fs::read_dir(state.tmp_dir()) {
            for e in rd.flatten() {
                remove_file_quiet(&e.path());
            }
        }
        let known: HashSet<PathBuf> = state
            .index
            .tracks()?
            .into_iter()
            .map(|t| state.abs(&t.path))
            .collect();
        for t in state.index.tracks()? {
            if !state.abs(&t.path).is_file() {
                tracing::warn!(
                    "offline file of track {} is missing, dropping it from the index",
                    t.track.id
                );
                state.index.delete_track(t.track.id)?;
            }
        }
        if let Ok(rd) = fs::read_dir(state.root.join(TRACKS_DIR)) {
            for e in rd.flatten() {
                if !known.contains(&e.path()) {
                    remove_file_quiet(&e.path());
                }
            }
        }
        state.gc_covers()?;

        let cipher = Aes256Gcm::new_from_slice(&key.key).map_err(|e| Error::Key(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(Inner {
                state: Mutex::new(state),
                cipher,
                max_bytes: AtomicU64::new(config.max_size_mb.saturating_mul(MB)),
            }),
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn cipher(&self) -> Aes256Gcm {
        self.inner.cipher.clone()
    }

    pub fn root(&self) -> PathBuf {
        self.lock().root.clone()
    }

    /// Size limit in bytes, 0 = unlimited.
    pub fn max_size_bytes(&self) -> u64 {
        self.inner.max_bytes.load(Ordering::Relaxed)
    }

    pub fn set_max_size_mb(&self, mb: u64) {
        self.inner
            .max_bytes
            .store(mb.saturating_mul(MB), Ordering::Relaxed);
    }

    /// Bytes used on disk: encrypted tracks and cached pictures.
    pub fn total_size(&self) -> Result<u64> {
        self.lock().used_bytes()
    }

    pub fn is_downloaded(&self, track_id: Id) -> bool {
        self.lock().index.is_downloaded(track_id).unwrap_or(false)
    }

    pub fn downloaded_track(&self, track_id: Id) -> Result<Option<DownloadedTrack>> {
        let st = self.lock();
        Ok(st.index.track(track_id)?.map(|r| st.downloaded(r)))
    }

    /// Every downloaded track, most recent first.
    pub fn tracks(&self) -> Result<Vec<DownloadedTrack>> {
        let st = self.lock();
        Ok(st
            .index
            .tracks()?
            .into_iter()
            .map(|r| st.downloaded(r))
            .collect())
    }

    /// Opens a downloaded track for playback: decrypts on the fly and supports seeking.
    pub fn open(&self, track_id: Id) -> Result<OfflineReader> {
        let path = {
            let st = self.lock();
            let row = st
                .index
                .track(track_id)?
                .ok_or(Error::NotDownloaded(track_id))?;
            st.abs(&row.path)
        };
        let file = File::open(path)?;
        EncryptedReader::new(file, self.cipher(), track_id)
    }

    /// Decrypts the whole file to check it was not altered.
    pub fn verify_track(&self, track_id: Id) -> Result<()> {
        self.open(track_id)?.verify()
    }

    pub fn albums(&self) -> Result<Vec<CollectionInfo>> {
        self.collections(Some(CollectionKind::Album))
    }

    pub fn playlists(&self) -> Result<Vec<CollectionInfo>> {
        self.collections(Some(CollectionKind::Playlist))
    }

    /// Downloaded albums and playlists, most recent first.
    pub fn collections(&self, kind: Option<CollectionKind>) -> Result<Vec<CollectionInfo>> {
        let st = self.lock();
        st.index
            .collections(kind)?
            .into_iter()
            .map(|r| st.collection_info(r))
            .collect()
    }

    pub fn collection(&self, kind: CollectionKind, id: Id) -> Result<Option<CollectionInfo>> {
        let st = self.lock();
        st.index
            .collection(kind, id)?
            .map(|r| st.collection_info(r))
            .transpose()
    }

    /// The downloaded tracks of a collection, in album/playlist order.
    pub fn collection_tracks(&self, kind: CollectionKind, id: Id) -> Result<Vec<DownloadedTrack>> {
        let st = self.lock();
        let mut out = Vec::new();
        for t in st.index.members(kind, id)? {
            if let Some(row) = st.index.track(t)? {
                out.push(st.downloaded(row));
            }
        }
        Ok(out)
    }

    /// A downloaded album as the UI's `Album`, holding only the tracks available offline.
    pub fn offline_album(&self, id: Id) -> Result<Option<Album>> {
        let Some(meta) = self.collection_meta(CollectionKind::Album, id)? else {
            return Ok(None);
        };
        let mut album: Album = serde_json::from_str(&meta)?;
        album.tracks = self
            .collection_tracks(CollectionKind::Album, id)?
            .into_iter()
            .map(|d| d.track)
            .collect();
        Ok(Some(album))
    }

    /// A downloaded playlist as the UI's `Playlist`, holding only the tracks available offline.
    pub fn offline_playlist(&self, id: Id) -> Result<Option<Playlist>> {
        let Some(meta) = self.collection_meta(CollectionKind::Playlist, id)? else {
            return Ok(None);
        };
        let mut playlist: Playlist = serde_json::from_str(&meta)?;
        playlist.tracks = self
            .collection_tracks(CollectionKind::Playlist, id)?
            .into_iter()
            .map(|d| d.track)
            .collect();
        Ok(Some(playlist))
    }

    fn collection_meta(&self, kind: CollectionKind, id: Id) -> Result<Option<String>> {
        Ok(self.lock().index.collection(kind, id)?.map(|c| c.meta))
    }

    /// Deletes one downloaded track, also from the collections that held it (the next sync of
    /// such a collection downloads it again) and from the download queue. Returns false when
    /// there was nothing to delete.
    ///
    /// Use [`DownloadManager::delete_track`](crate::DownloadManager::delete_track) while a
    /// download manager is running: it also stops a download of the track in progress.
    pub fn delete_track(&self, track_id: Id) -> Result<bool> {
        let st = self.lock();
        let queued = st.index.transaction(|ix| {
            for (kind, cid) in ix.collections_of_track(track_id)? {
                let members: Vec<Id> = ix
                    .members(kind, cid)?
                    .into_iter()
                    .filter(|t| *t != track_id)
                    .collect();
                ix.set_members(kind, cid, &members)?;
            }
            ix.queue_delete(track_id)
        })?;
        let existed = st.purge_track(track_id)?;
        st.gc_covers()?;
        Ok(existed || queued)
    }

    /// Deletes an album/playlist and the tracks only it needed (tracks downloaded on their own,
    /// or held by another collection, stay). Returns false when it was not downloaded.
    pub fn delete_collection(&self, kind: CollectionKind, id: Id) -> Result<bool> {
        Ok(self.delete_collection_inner(kind, id)?.is_some())
    }

    /// Like [`delete_collection`](Self::delete_collection); also returns the queue entries it
    /// dropped, so the download manager can stop them.
    pub(crate) fn delete_collection_inner(
        &self,
        kind: CollectionKind,
        id: Id,
    ) -> Result<Option<Vec<Id>>> {
        let st = self.lock();
        if st.index.collection(kind, id)?.is_none() {
            return Ok(None);
        }
        let dropped = st.index.transaction(|ix| {
            let members = ix.members(kind, id)?;
            ix.delete_collection(kind, id)?;
            let mut dropped = Vec::new();
            for m in members {
                if ix.is_referenced(m)? {
                    continue;
                }
                if matches!(ix.queue_get(m)?, Some(q) if !q.explicit) {
                    ix.queue_delete(m)?;
                    dropped.push(m);
                }
            }
            Ok(dropped)
        })?;
        st.purge_orphans()?;
        st.gc_covers()?;
        Ok(Some(dropped))
    }

    /// Path of the cached picture, if it was downloaded.
    pub fn cover_path(&self, picture: &Picture) -> Option<PathBuf> {
        let name = cover_file_name(picture)?;
        let path = self.lock().root.join(COVERS_DIR).join(name);
        path.is_file().then_some(path)
    }

    pub fn cover_bytes(&self, picture: &Picture) -> Option<Vec<u8>> {
        fs::read(self.cover_path(picture)?).ok()
    }

    pub(crate) fn has_cover(&self, picture: &Picture) -> bool {
        cover_file_name(picture).is_none() || self.cover_path(picture).is_some()
    }

    pub(crate) fn store_cover(&self, picture: &Picture, bytes: &[u8]) -> Result<()> {
        let Some(name) = cover_file_name(picture) else {
            return Ok(());
        };
        let st = self.lock();
        let dir = st.root.join(COVERS_DIR);
        let tmp = st.tmp_dir().join(format!("{name}.part"));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, dir.join(name))?;
        Ok(())
    }

    /// Moves the whole library (files, covers, index) to another folder and keeps using it from
    /// there. The old folder is cleaned up afterwards (best effort: a file still open for playback
    /// is left behind). On failure nothing changes.
    ///
    /// Downloads in progress write into the old folder: use
    /// [`DownloadManager::move_library`](crate::DownloadManager::move_library), which pauses them.
    pub fn move_to(&self, new_root: &Path) -> Result<()> {
        let mut st = self.lock();
        fs::create_dir_all(new_root)?;
        let new = new_root.canonicalize()?;
        let old = st.root.canonicalize()?;
        if new == old {
            return Ok(());
        }
        if new.starts_with(&old) || old.starts_with(&new) {
            return Err(Error::InvalidDestination(
                "the new folder cannot contain or be inside the current one".into(),
            ));
        }
        if new.join(INDEX_FILE).exists() {
            return Err(Error::InvalidDestination(
                "it already holds an offline library".into(),
            ));
        }
        let copy = || -> Result<Index> {
            make_dirs(&new)?;
            copy_dir_files(&old.join(TRACKS_DIR), &new.join(TRACKS_DIR))?;
            copy_dir_files(&old.join(COVERS_DIR), &new.join(COVERS_DIR))?;
            st.index.copy_to(&new.join(INDEX_FILE))?;
            Index::open(&new.join(INDEX_FILE))
        };
        let index = match copy() {
            Ok(ix) => ix,
            Err(e) => {
                for d in [TRACKS_DIR, COVERS_DIR, TMP_DIR] {
                    let _ = fs::remove_dir_all(new.join(d));
                }
                let _ = fs::remove_file(new.join(INDEX_FILE));
                return Err(e);
            }
        };
        let old_state = std::mem::replace(
            &mut *st,
            State {
                root: new_root.to_path_buf(),
                index,
            },
        );
        drop(st);
        drop(old_state.index);
        for d in [TRACKS_DIR, COVERS_DIR, TMP_DIR] {
            if let Ok(rd) = fs::read_dir(old.join(d)) {
                for e in rd.flatten() {
                    remove_file_quiet(&e.path());
                }
            }
            let _ = fs::remove_dir(old.join(d));
        }
        remove_file_quiet(&old.join(INDEX_FILE));
        let _ = fs::remove_dir(&old);
        Ok(())
    }
}

/// How a finished download ended up in the library.
pub(crate) enum Commit {
    Stored {
        size: u64,
    },
    /// The queue entry was removed (cancelled, or dropped by a sync) while downloading.
    NotWanted,
}

impl Library {
    /// Seals a finished download: checks it is still wanted and fits, moves it into place and
    /// records it, atomically with respect to the index.
    pub(crate) fn commit_download(
        &self,
        track: &Track,
        quality: AudioQuality,
        tmp: &Path,
        size: u64,
    ) -> Result<Commit> {
        let st = self.lock();
        let Some(queued) = st.index.queue_get(track.id)? else {
            return Ok(Commit::NotWanted);
        };
        let limit = self.max_size_bytes();
        if limit > 0 {
            let replaced = st.index.track(track.id)?.map_or(0, |r| r.size);
            let used = st.used_bytes()?.saturating_sub(replaced);
            if used + size > limit {
                return Err(Error::LimitReached {
                    used,
                    needed: size,
                    limit,
                });
            }
        }
        let rel = format!("{TRACKS_DIR}/{}.{TRACK_EXT}", track.id);
        let dest = st.abs(&rel);
        fs::rename(tmp, &dest)?;
        let row = TrackRow {
            track: track.clone(),
            quality,
            size,
            path: rel,
            downloaded_at: now_secs(),
            explicit: queued.explicit,
        };
        st.index.transaction(|ix| {
            ix.upsert_track(&row)?;
            ix.queue_delete(track.id)?;
            Ok(())
        })?;
        Ok(Commit::Stored { size })
    }
}
