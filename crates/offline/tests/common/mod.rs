//! Shared test support: a fake `TrackFetcher` and helpers.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use dz_core::{AlbumRef, ArtistRef, AudioQuality, Id, Picture, Track};
use dz_offline::{
    DownloadManager, FetchError, FetchedAudio, Library, LibraryConfig, ManagerConfig, TrackFetcher,
};
use futures_util::stream;
use tempfile::TempDir;

/// Deterministic audio bytes of a track: distinct per id, `len` bytes long.
pub fn audio_bytes(id: Id, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i as u64).wrapping_mul(31).wrapping_add(id * 7) % 251) as u8)
        .collect()
}

pub const AUDIO_LEN: usize = 200_000; // several 64 KiB chunks

pub fn track(id: Id) -> Track {
    Track {
        id,
        title: format!("Track {id}"),
        artists: vec![ArtistRef {
            id: 9,
            name: "Artist".into(),
            picture: Picture {
                md5: "artistmd5".into(),
                kind: "artist".into(),
            },
        }],
        album: AlbumRef {
            id: 5,
            title: "Album".into(),
            cover: Picture {
                md5: "covermd5".into(),
                kind: "cover".into(),
            },
        },
        duration_secs: 10,
        readable: true,
        available_qualities: vec![AudioQuality::Mp3_128, AudioQuality::Mp3_320],
        ..Track::default()
    }
}

#[derive(Default)]
pub struct Behaviour {
    /// Fetches of these tracks fail this many times (transient) before working.
    pub fail_times: HashMap<Id, usize>,
    /// These tracks always fail with a permanent error.
    pub permanent: HashSet<Id>,
    /// These tracks stall forever after `stall_after` bytes (a dropped connection).
    pub stall: HashSet<Id>,
    /// Length of the audio, default `AUDIO_LEN`.
    pub len: HashMap<Id, usize>,
    /// Delay between 16 KiB pieces, to make a download last.
    pub piece_delay: Duration,
}

pub struct FakeFetcher {
    pub behaviour: Mutex<Behaviour>,
    pub fetches: AtomicUsize,
    pub cover_fetches: AtomicUsize,
    attempts: Mutex<HashMap<Id, usize>>,
}

impl FakeFetcher {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            behaviour: Mutex::new(Behaviour::default()),
            fetches: AtomicUsize::new(0),
            cover_fetches: AtomicUsize::new(0),
            attempts: Mutex::new(HashMap::new()),
        })
    }

    pub fn with(self: &Arc<Self>, f: impl FnOnce(&mut Behaviour)) -> Arc<Self> {
        f(&mut self.behaviour.lock().unwrap());
        self.clone()
    }

    pub fn attempts_of(&self, id: Id) -> usize {
        self.attempts.lock().unwrap().get(&id).copied().unwrap_or(0)
    }
}

#[async_trait]
impl TrackFetcher for FakeFetcher {
    async fn fetch(
        &self,
        track: &Track,
        quality: AudioQuality,
    ) -> Result<FetchedAudio, FetchError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let attempt = {
            let mut a = self.attempts.lock().unwrap();
            let n = a.entry(track.id).or_default();
            *n += 1;
            *n
        };
        let (fail, permanent, stall, len, delay) = {
            let b = self.behaviour.lock().unwrap();
            (
                b.fail_times.get(&track.id).copied().unwrap_or(0),
                b.permanent.contains(&track.id),
                b.stall.contains(&track.id),
                b.len.get(&track.id).copied().unwrap_or(AUDIO_LEN),
                b.piece_delay,
            )
        };
        if permanent {
            return Err(FetchError::permanent("track was removed"));
        }
        if attempt <= fail {
            return Err(FetchError::transient("connection reset"));
        }
        let data = audio_bytes(track.id, len);
        let pieces: Vec<Vec<u8>> = data.chunks(16 * 1024).map(<[u8]>::to_vec).collect();
        let first = if stall {
            pieces.len() / 2
        } else {
            pieces.len()
        };
        let items = stream::unfold(
            (pieces.into_iter().take(first), stall),
            move |(mut it, stall)| async move {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                match it.next() {
                    Some(p) => Some((Ok(p), (it, stall))),
                    None if stall => {
                        std::future::pending::<()>().await;
                        None
                    }
                    None => None,
                }
            },
        );
        Ok(FetchedAudio {
            stream: Box::pin(items),
            quality: if quality == AudioQuality::Flac {
                AudioQuality::Mp3_320
            } else {
                quality
            },
            size_hint: Some(len as u64),
        })
    }

    async fn fetch_cover(
        &self,
        picture: &Picture,
        _size: u32,
    ) -> Result<Option<Vec<u8>>, FetchError> {
        self.cover_fetches.fetch_add(1, Ordering::SeqCst);
        Ok(Some(format!("jpeg:{}", picture.md5).into_bytes()))
    }
}

pub struct Env {
    pub dir: TempDir,
}

impl Env {
    pub fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    pub fn config(&self) -> LibraryConfig {
        LibraryConfig::new(
            self.dir.path().join("library"),
            self.dir.path().join("config").join("offline.key"),
        )
    }

    pub fn library(&self) -> Library {
        Library::load(&self.config()).unwrap()
    }

    pub fn manager(&self, fetcher: &Arc<FakeFetcher>) -> DownloadManager {
        self.manager_for(self.library(), fetcher)
    }

    pub fn manager_for(&self, library: Library, fetcher: &Arc<FakeFetcher>) -> DownloadManager {
        DownloadManager::new(library, fetcher.clone(), fast_config()).unwrap()
    }
}

pub fn fast_config() -> ManagerConfig {
    ManagerConfig {
        concurrent: 2,
        max_attempts: 3,
        backoff_base: Duration::from_millis(20),
        backoff_max: Duration::from_millis(200),
    }
}

/// Waits (bounded) for the queue to drain.
pub async fn settle(m: &DownloadManager) {
    tokio::time::timeout(Duration::from_secs(20), m.wait_idle())
        .await
        .expect("the queue should drain");
}
