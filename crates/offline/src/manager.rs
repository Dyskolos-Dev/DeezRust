//! The download manager: a persisted queue of tracks served by a pool of tokio workers.
//!
//! The index is the source of truth for *what* must be downloaded (so the queue survives a
//! restart); the manager mirrors it in memory to schedule and report progress. A download writes
//! into `tmp/` and is renamed into place only once complete, so a crash never leaves a
//! half-written file in the library. Downloads are restarted from the beginning after an
//! interruption: the fetcher streams whole files.
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dz_core::settings::Downloads;
use dz_core::{Album, AudioQuality, Id, Picture, Playlist, Track};
use futures_util::StreamExt;
use tokio::sync::{broadcast, mpsc, watch};

use crate::error::{Error, Result};
use crate::fetch::{FetchError, TrackFetcher};
use crate::format::EncryptWriter;
use crate::index::{CollectionKind, CollectionRow, QueueRow, QueueState};
use crate::library::{now_secs, track_pictures, Commit, Library, State};

/// Size requested for cached pictures.
pub const COVER_SIZE: u32 = 500;
const MAX_WORKERS: usize = 16;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct ManagerConfig {
    /// Parallel downloads (`Downloads::concurrent`), clamped to 1..=16.
    pub concurrent: u8,
    /// A track failing this many times is parked as failed.
    pub max_attempts: u32,
    /// First retry delay; doubles after each failure.
    pub backoff_base: Duration,
    pub backoff_max: Duration,
}

impl Default for ManagerConfig {
    fn default() -> Self {
        Self {
            concurrent: 3,
            max_attempts: 5,
            backoff_base: Duration::from_secs(2),
            backoff_max: Duration::from_secs(60),
        }
    }
}

impl ManagerConfig {
    pub fn from_settings(downloads: &Downloads) -> Self {
        Self {
            concurrent: downloads.concurrent,
            ..Self::default()
        }
    }
}

/// What the UI listens to (see [`DownloadManager::subscribe`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    TrackQueued {
        track_id: Id,
    },
    TrackStarted {
        track_id: Id,
    },
    TrackProgress {
        track_id: Id,
        bytes: u64,
        total: Option<u64>,
    },
    TrackDone {
        track_id: Id,
        quality: AudioQuality,
        size_bytes: u64,
    },
    /// An attempt failed; another one starts after `delay`.
    TrackRetrying {
        track_id: Id,
        attempt: u32,
        delay: Duration,
        error: String,
    },
    /// Gave up (or failed for good): the track stays in the queue as failed until retried or cancelled.
    TrackFailed {
        track_id: Id,
        error: String,
    },
    TrackPaused {
        track_id: Id,
    },
    TrackCancelled {
        track_id: Id,
    },
    CollectionProgress {
        kind: CollectionKind,
        id: Id,
        done: usize,
        total: usize,
        failed: usize,
    },
    CollectionDone {
        kind: CollectionKind,
        id: Id,
    },
    QueuePaused,
    QueueResumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Queued,
    Downloading,
    /// Failed an attempt, waiting before the next one.
    Waiting,
    Paused,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueueItem {
    pub track: Track,
    pub quality: AudioQuality,
    pub status: ItemStatus,
    pub attempts: u32,
    pub bytes: u64,
    pub total_bytes: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueueSnapshot {
    pub paused: bool,
    pub items: Vec<QueueItem>,
}

/// What a collection download/sync changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Tracks that joined the collection since the last sync.
    pub added: Vec<Id>,
    /// Tracks that left it (their files are deleted unless something else needs them).
    pub removed: Vec<Id>,
    /// Tracks put in the download queue (new ones, plus earlier ones still missing).
    pub queued: usize,
    /// Tracks left out because they are unreadable for this account, or listed twice.
    pub skipped: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Signal {
    Run,
    /// Park this track as paused.
    Pause,
    /// Back to the queue (global pause, library move, shutdown).
    Requeue,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Queued,
    Running,
    Paused,
    Failed,
}

struct Job {
    track: Track,
    quality: AudioQuality,
    seq: i64,
    status: Status,
    attempts: u32,
    error: Option<String>,
    retry_at: Option<Instant>,
    signal: Option<watch::Sender<Signal>>,
    bytes: u64,
    total: Option<u64>,
}

impl Job {
    fn from_row(q: QueueRow) -> Self {
        Self {
            track: q.track,
            quality: q.quality,
            seq: q.seq,
            status: match q.state {
                QueueState::Queued => Status::Queued,
                QueueState::Paused => Status::Paused,
                QueueState::Failed => Status::Failed,
            },
            attempts: q.attempts,
            error: q.error,
            retry_at: None,
            signal: None,
            bytes: 0,
            total: None,
        }
    }
}

struct Sched {
    jobs: BTreeMap<Id, Job>,
    paused_all: bool,
    /// Pause requests of internal operations (library move).
    holds: u32,
    concurrent: usize,
    alive: [bool; MAX_WORKERS],
    shutdown: bool,
}

struct Retry {
    max_attempts: u32,
    base: Duration,
    max: Duration,
}

struct Shared {
    library: Library,
    fetcher: Arc<dyn TrackFetcher>,
    sched: Mutex<Sched>,
    retry: Mutex<Retry>,
    rev: watch::Sender<u64>,
    events: broadcast::Sender<Event>,
}

struct Running {
    track: Track,
    quality: AudioQuality,
    rx: watch::Receiver<Signal>,
}

enum Next {
    Job(Box<Running>),
    Wait(Option<Instant>),
    Exit,
}

enum Outcome {
    Done {
        quality: AudioQuality,
        size: u64,
    },
    /// Not in the queue any more when it finished.
    NotWanted,
    Stopped(Signal),
    Failed(Error),
}

enum Msg {
    Data(Vec<u8>),
    Finish,
}

/// Rough size of a track, to refuse a download that cannot fit before starting it.
fn estimate_bytes(track: &Track, quality: AudioQuality) -> u64 {
    let rate = match quality {
        AudioQuality::Mp3_128 => 16_000,
        AudioQuality::Mp3_320 => 40_000,
        AudioQuality::Flac => 100_000,
    };
    u64::from(track.duration_secs) * rate
}

static PART_COUNTER: AtomicU64 = AtomicU64::new(0);

async fn stop_signal(rx: &mut watch::Receiver<Signal>) -> Signal {
    loop {
        let current = *rx.borrow_and_update();
        if current != Signal::Run {
            return current;
        }
        if rx.changed().await.is_err() {
            return Signal::Requeue;
        }
    }
}

impl Shared {
    fn sched(&self) -> MutexGuard<'_, Sched> {
        self.sched.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn bump(&self) {
        self.rev.send_modify(|v| *v += 1);
    }

    fn emit(&self, ev: Event) {
        let _ = self.events.send(ev);
    }

    fn persist(&self, id: Id, state: QueueState, attempts: u32, error: Option<&str>) {
        if let Err(e) = self
            .library
            .lock()
            .index
            .queue_update(id, state, attempts, error)
        {
            tracing::warn!("could not persist the queue entry of track {id}: {e}");
        }
    }

    fn emit_collection(&self, st: &State, kind: CollectionKind, id: Id) {
        match st.index.collection_counts(kind, id) {
            Ok((total, done, failed)) => {
                self.emit(Event::CollectionProgress {
                    kind,
                    id,
                    done,
                    total,
                    failed,
                });
                if total > 0 && done == total {
                    self.emit(Event::CollectionDone { kind, id });
                }
            }
            Err(e) => tracing::warn!("could not read the progress of {} {id}: {e}", kind.as_str()),
        }
    }

    fn emit_collections_of(&self, track_id: Id) {
        let st = self.library.lock();
        if let Ok(list) = st.index.collections_of_track(track_id) {
            for (kind, id) in list {
                self.emit_collection(&st, kind, id);
            }
        }
    }

    fn is_idle(&self) -> bool {
        let s = self.sched();
        let blocked = s.paused_all || s.holds > 0 || s.shutdown;
        !s.jobs
            .values()
            .any(|j| j.status == Status::Running || (!blocked && j.status == Status::Queued))
    }

    fn take_next(&self, worker: usize) -> Next {
        let mut s = self.sched();
        if s.shutdown || worker >= s.concurrent {
            s.alive[worker] = false;
            return Next::Exit;
        }
        if s.paused_all || s.holds > 0 {
            return Next::Wait(None);
        }
        let now = Instant::now();
        let mut next_retry: Option<Instant> = None;
        let mut pick: Option<(i64, Id)> = None;
        for (id, job) in &s.jobs {
            if job.status != Status::Queued {
                continue;
            }
            if let Some(at) = job.retry_at.filter(|at| *at > now) {
                next_retry = Some(next_retry.map_or(at, |n| n.min(at)));
                continue;
            }
            if pick.is_none_or(|(seq, _)| job.seq < seq) {
                pick = Some((job.seq, *id));
            }
        }
        let Some((_, id)) = pick else {
            return Next::Wait(next_retry);
        };
        let job = s.jobs.get_mut(&id).expect("picked job exists");
        let (tx, rx) = watch::channel(Signal::Run);
        job.status = Status::Running;
        job.retry_at = None;
        job.signal = Some(tx);
        job.bytes = 0;
        job.total = None;
        Next::Job(Box::new(Running {
            track: job.track.clone(),
            quality: job.quality,
            rx,
        }))
    }

    fn spawn_worker(self: &Arc<Self>, id: usize) {
        let shared = self.clone();
        tokio::spawn(async move { shared.worker(id).await });
    }

    async fn worker(self: Arc<Self>, id: usize) {
        let mut rev = self.rev.subscribe();
        loop {
            // Mark the current revision as seen *before* looking at the state: a change after
            // this point wakes `changed()` below, so no wake-up is lost.
            rev.borrow_and_update();
            match self.take_next(id) {
                Next::Exit => break,
                Next::Job(mut run) => {
                    let track_id = run.track.id;
                    self.emit(Event::TrackStarted { track_id });
                    let outcome = self.download(&mut run).await;
                    self.finish(&run, outcome);
                }
                Next::Wait(deadline) => {
                    tokio::select! {
                        r = rev.changed() => if r.is_err() { break },
                        () = async {
                            match deadline {
                                Some(d) => tokio::time::sleep_until(d.into()).await,
                                None => std::future::pending().await,
                            }
                        } => {}
                    }
                }
            }
        }
    }

    /// Streams one track into an encrypted temp file and commits it.
    async fn download(&self, run: &mut Running) -> Outcome {
        let track = run.track.clone();
        let fetched = tokio::select! {
            r = self.fetcher.fetch(&track, run.quality) => match r {
                Ok(f) => f,
                Err(e) => return Outcome::Failed(e.into()),
            },
            s = stop_signal(&mut run.rx) => return Outcome::Stopped(s),
        };
        let quality = fetched.quality;
        let total = fetched.size_hint;
        let mut stream = fetched.stream;

        let tmp = self.library.lock().tmp_dir().join(format!(
            "{}-{}.part",
            track.id,
            PART_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let file = match File::create(&tmp) {
            Ok(f) => f,
            Err(e) => return Outcome::Failed(e.into()),
        };
        let (tx, mut rx) = mpsc::channel::<Msg>(8);
        let cipher = self.library.cipher();
        let track_id = track.id;
        // Encryption and disk writes happen off the async threads.
        let writer = tokio::task::spawn_blocking(move || -> io::Result<u64> {
            let mut w = EncryptWriter::new(BufWriter::new(file), cipher, track_id)?;
            loop {
                match rx.blocking_recv() {
                    Some(Msg::Data(d)) => w.write_all(&d)?,
                    Some(Msg::Finish) => break,
                    None => {
                        return Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "download aborted",
                        ))
                    }
                }
            }
            let (bw, _plain, file_len) = w.finish()?;
            bw.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            Ok(file_len)
        });

        let mut bytes = 0u64;
        let mut last_emit = Instant::now() - PROGRESS_EVERY;
        let streamed: std::result::Result<(), Outcome> = loop {
            tokio::select! {
                s = stop_signal(&mut run.rx) => break Err(Outcome::Stopped(s)),
                item = stream.next() => match item {
                    None => break Ok(()),
                    Some(Err(e)) => break Err(Outcome::Failed(e.into())),
                    Some(Ok(chunk)) => {
                        bytes += chunk.len() as u64;
                        if tx.send(Msg::Data(chunk)).await.is_err() {
                            break Ok(()); // the writer died: its error is reported below
                        }
                        if last_emit.elapsed() >= PROGRESS_EVERY {
                            last_emit = Instant::now();
                            self.report_progress(track_id, bytes, total);
                        }
                    }
                },
            }
        };
        let discard = |tmp: &Path| {
            let _ = std::fs::remove_file(tmp);
        };
        if let Err(outcome) = streamed {
            drop(tx);
            let _ = writer.await;
            discard(&tmp);
            return outcome;
        }
        if bytes == 0 {
            drop(tx);
            let _ = writer.await;
            discard(&tmp);
            return Outcome::Failed(FetchError::transient("the audio stream was empty").into());
        }
        let _ = tx.send(Msg::Finish).await;
        drop(tx);
        let file_len = match writer.await {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => {
                discard(&tmp);
                return Outcome::Failed(e.into());
            }
            Err(e) => {
                discard(&tmp);
                return Outcome::Failed(io::Error::other(e).into());
            }
        };
        self.report_progress(track_id, bytes, total);

        self.ensure_covers(&track).await;
        match self
            .library
            .commit_download(&track, quality, &tmp, file_len)
        {
            Ok(Commit::Stored { size }) => Outcome::Done { quality, size },
            Ok(Commit::NotWanted) => {
                discard(&tmp);
                Outcome::NotWanted
            }
            Err(e) => {
                discard(&tmp);
                Outcome::Failed(e)
            }
        }
    }

    fn report_progress(&self, track_id: Id, bytes: u64, total: Option<u64>) {
        if let Some(job) = self.sched().jobs.get_mut(&track_id) {
            job.bytes = bytes;
            job.total = total;
        }
        self.emit(Event::TrackProgress {
            track_id,
            bytes,
            total,
        });
    }

    async fn ensure_covers(&self, track: &Track) {
        for p in track_pictures(track) {
            self.ensure_cover(&p).await;
        }
    }

    async fn ensure_cover(&self, picture: &Picture) {
        if self.library.has_cover(picture) {
            return;
        }
        match self.fetcher.fetch_cover(picture, COVER_SIZE).await {
            Ok(Some(bytes)) if !bytes.is_empty() => {
                if let Err(e) = self.library.store_cover(picture, &bytes) {
                    tracing::warn!("could not store a cover: {e}");
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("could not download a cover: {e}"),
        }
    }

    /// Applies the result of one attempt to the queue.
    fn finish(&self, run: &Running, outcome: Outcome) {
        let id = run.track.id;
        let cancelled = *run.rx.borrow() == Signal::Cancel;
        let outcome = match outcome {
            Outcome::Failed(_) | Outcome::Stopped(_) if cancelled => {
                Outcome::Stopped(Signal::Cancel)
            }
            o => o,
        };
        match outcome {
            Outcome::Done { quality, size } => {
                self.sched().jobs.remove(&id);
                self.emit(Event::TrackDone {
                    track_id: id,
                    quality,
                    size_bytes: size,
                });
                self.emit_collections_of(id);
            }
            Outcome::NotWanted | Outcome::Stopped(Signal::Cancel) => {
                self.sched().jobs.remove(&id);
                self.emit(Event::TrackCancelled { track_id: id });
                self.emit_collections_of(id);
            }
            Outcome::Stopped(Signal::Pause) => {
                let attempts = self.set_status(id, Status::Paused);
                self.persist(id, QueueState::Paused, attempts, None);
                self.emit(Event::TrackPaused { track_id: id });
            }
            Outcome::Stopped(Signal::Requeue | Signal::Run) => {
                self.set_status(id, Status::Queued);
            }
            Outcome::Failed(err) => self.fail(id, &err),
        }
        self.bump();
    }

    fn set_status(&self, id: Id, status: Status) -> u32 {
        let mut s = self.sched();
        match s.jobs.get_mut(&id) {
            Some(job) => {
                job.status = status;
                job.signal = None;
                job.retry_at = None;
                job.attempts
            }
            None => 0,
        }
    }

    fn fail(&self, id: Id, err: &Error) {
        let (max_attempts, base, max) = {
            let r = self.retry.lock().unwrap_or_else(|e| e.into_inner());
            (r.max_attempts, r.base, r.max)
        };
        let message = err.to_string();
        let (attempts, retry_in) = {
            let mut s = self.sched();
            let Some(job) = s.jobs.get_mut(&id) else {
                return;
            };
            job.attempts += 1;
            job.signal = None;
            job.error = Some(message.clone());
            if err.is_retryable() && job.attempts < max_attempts {
                let delay = base
                    .saturating_mul(2u32.saturating_pow(job.attempts - 1))
                    .min(max);
                job.status = Status::Queued;
                job.retry_at = Some(Instant::now() + delay);
                (job.attempts, Some(delay))
            } else {
                job.status = Status::Failed;
                (job.attempts, None)
            }
        };
        match retry_in {
            Some(delay) => {
                tracing::debug!(
                    "track {id}: attempt {attempts} failed ({message}), retrying in {delay:?}"
                );
                self.persist(id, QueueState::Queued, attempts, Some(&message));
                self.emit(Event::TrackRetrying {
                    track_id: id,
                    attempt: attempts,
                    delay,
                    error: message,
                });
            }
            None => {
                tracing::warn!("track {id}: giving up after {attempts} attempt(s): {message}");
                self.persist(id, QueueState::Failed, attempts, Some(&message));
                self.emit(Event::TrackFailed {
                    track_id: id,
                    error: message,
                });
                self.emit_collections_of(id);
            }
        }
    }

    /// Stops a track in memory (its index entry is already gone). Returns whether it was known.
    fn drop_job(&self, id: Id) -> bool {
        let mut s = self.sched();
        let Some(job) = s.jobs.get(&id) else {
            return false;
        };
        if job.status == Status::Running {
            if let Some(tx) = &job.signal {
                tx.send_replace(Signal::Cancel);
            }
            // The worker removes it and announces the cancellation.
            return true;
        }
        s.jobs.remove(&id);
        drop(s);
        self.emit(Event::TrackCancelled { track_id: id });
        true
    }

    /// Asks every running download to stop with `signal` (a cancel in progress is not overridden).
    fn signal_running(&self, signal: Signal) {
        for job in self.sched().jobs.values() {
            if job.status == Status::Running {
                if let Some(tx) = &job.signal {
                    tx.send_if_modified(|cur| {
                        let changed = *cur == Signal::Run;
                        if changed {
                            *cur = signal;
                        }
                        changed
                    });
                }
            }
        }
    }

    fn has_running(&self) -> bool {
        self.sched()
            .jobs
            .values()
            .any(|j| j.status == Status::Running)
    }

    async fn wait_no_running(&self) {
        let mut rx = self.rev.subscribe();
        loop {
            rx.borrow_and_update();
            if !self.has_running() {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }
}

struct Guard {
    shared: Arc<Shared>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Last handle gone: stop the workers. Queued downloads stay in the index.
        self.shared.sched().shutdown = true;
        self.shared.signal_running(Signal::Requeue);
        self.shared.bump();
    }
}

/// Handle on the download queue. Cheap to clone; when the last clone is dropped the workers
/// stop and the queue stays in the index for the next start.
#[derive(Clone)]
pub struct DownloadManager {
    shared: Arc<Shared>,
    _guard: Arc<Guard>,
}

impl DownloadManager {
    /// Starts the workers and resumes the queue left in the index. Must run inside a tokio runtime.
    pub fn new(
        library: Library,
        fetcher: Arc<dyn TrackFetcher>,
        config: ManagerConfig,
    ) -> Result<Self> {
        let jobs = library
            .lock()
            .index
            .queue_all()?
            .into_iter()
            .map(|q| (q.track.id, Job::from_row(q)))
            .collect();
        let concurrent = usize::from(config.concurrent).clamp(1, MAX_WORKERS);
        let (rev, _) = watch::channel(0u64);
        let (events, _) = broadcast::channel(1024);
        let shared = Arc::new(Shared {
            library,
            fetcher,
            sched: Mutex::new(Sched {
                jobs,
                paused_all: false,
                holds: 0,
                concurrent,
                alive: [false; MAX_WORKERS],
                shutdown: false,
            }),
            retry: Mutex::new(Retry {
                max_attempts: config.max_attempts.max(1),
                base: config.backoff_base,
                max: config.backoff_max,
            }),
            rev,
            events,
        });
        let manager = Self {
            _guard: Arc::new(Guard {
                shared: shared.clone(),
            }),
            shared,
        };
        manager.spawn_missing_workers();
        Ok(manager)
    }

    fn spawn_missing_workers(&self) {
        let mut s = self.shared.sched();
        for id in 0..s.concurrent {
            if !s.alive[id] {
                s.alive[id] = true;
                self.shared.spawn_worker(id);
            }
        }
    }

    pub fn library(&self) -> &Library {
        &self.shared.library
    }

    /// Progress and state events. A slow receiver misses events (`RecvError::Lagged`): re-read
    /// [`snapshot`](Self::snapshot) then.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.shared.events.subscribe()
    }

    /// Applies `Downloads::concurrent` and `Downloads::max_size_mb`. A changed folder is applied
    /// with [`move_library`](Self::move_library).
    pub fn apply_settings(&self, downloads: &Downloads) {
        self.shared.library.set_max_size_mb(downloads.max_size_mb);
        self.shared.sched().concurrent = usize::from(downloads.concurrent).clamp(1, MAX_WORKERS);
        self.spawn_missing_workers();
        self.shared.bump();
    }

    fn ensure_running(&self) -> Result<()> {
        if self.shared.sched().shutdown {
            return Err(Error::Shutdown);
        }
        Ok(())
    }

    // ---- enqueue ----

    /// Queues one track (a no-op when it is already downloaded or queued; either way the track
    /// then counts as asked for directly, so deleting a collection that holds it keeps it).
    ///
    /// Fails with [`Error::LimitReached`] when the library limit leaves no room for it.
    pub fn download_track(&self, track: Track, quality: AudioQuality) -> Result<()> {
        self.ensure_running()?;
        if !track.readable {
            return Err(Error::Unavailable(track.id));
        }
        let id = track.id;
        let est = estimate_bytes(&track, quality);
        let row = {
            let st = self.shared.library.lock();
            if st.index.is_downloaded(id)? {
                st.index.set_explicit(id, true)?;
                return Ok(());
            }
            if st.index.queue_get(id)?.is_some() {
                st.index.queue_set_explicit(id)?;
                return Ok(());
            }
            let limit = self.shared.library.max_size_bytes();
            if limit > 0 {
                let used = st.used_bytes()? + st.index.queue_pending_bytes()?;
                if used + est > limit {
                    return Err(Error::LimitReached {
                        used,
                        needed: est,
                        limit,
                    });
                }
            }
            let row = QueueRow {
                track,
                quality,
                seq: st.index.next_seq()?,
                state: QueueState::Queued,
                attempts: 0,
                error: None,
                explicit: true,
                est_bytes: est,
            };
            st.index.queue_insert(&row)?;
            row
        };
        self.shared.sched().jobs.insert(id, Job::from_row(row));
        self.shared.emit(Event::TrackQueued { track_id: id });
        self.shared.bump();
        Ok(())
    }

    /// Downloads an album (`album.tracks` must be filled in), or brings an already downloaded
    /// one up to date. See [`SyncReport`].
    pub fn download_album(&self, album: &Album, quality: AudioQuality) -> Result<SyncReport> {
        let target = Target {
            kind: CollectionKind::Album,
            id: album.id,
            title: &album.title,
            picture: &album.cover,
        };
        self.sync(target, meta_of(album)?, &album.tracks, quality, true)
    }

    /// Downloads a playlist (`playlist.tracks` must be filled in), or brings an already
    /// downloaded one up to date.
    pub fn download_playlist(
        &self,
        playlist: &Playlist,
        quality: AudioQuality,
    ) -> Result<SyncReport> {
        let target = Target {
            kind: CollectionKind::Playlist,
            id: playlist.id,
            title: &playlist.title,
            picture: &playlist.picture,
        };
        self.sync(target, meta_of(playlist)?, &playlist.tracks, quality, true)
    }

    /// Like [`download_album`](Self::download_album) but only for an album that is already
    /// downloaded ([`Error::NotFound`] otherwise): downloads the tracks added upstream, drops the
    /// removed ones.
    pub fn sync_album(&self, album: &Album, quality: AudioQuality) -> Result<SyncReport> {
        let target = Target {
            kind: CollectionKind::Album,
            id: album.id,
            title: &album.title,
            picture: &album.cover,
        };
        self.sync(target, meta_of(album)?, &album.tracks, quality, false)
    }

    /// Keeps a downloaded playlist in sync with its current content ([`Error::NotFound`] when
    /// it was never downloaded).
    pub fn sync_playlist(&self, playlist: &Playlist, quality: AudioQuality) -> Result<SyncReport> {
        let target = Target {
            kind: CollectionKind::Playlist,
            id: playlist.id,
            title: &playlist.title,
            picture: &playlist.picture,
        };
        self.sync(target, meta_of(playlist)?, &playlist.tracks, quality, false)
    }

    fn sync(
        &self,
        target: Target<'_>,
        meta: String,
        tracks: &[Track],
        quality: AudioQuality,
        create: bool,
    ) -> Result<SyncReport> {
        let Target {
            kind,
            id,
            title,
            picture,
        } = target;
        self.ensure_running()?;
        let mut seen = HashSet::new();
        let usable: Vec<&Track> = tracks
            .iter()
            .filter(|t| t.readable && seen.insert(t.id))
            .collect();
        let new_ids: Vec<Id> = usable.iter().map(|t| t.id).collect();
        let new_set: HashSet<Id> = new_ids.iter().copied().collect();
        let mut report = SyncReport {
            skipped: tracks.len() - usable.len(),
            ..SyncReport::default()
        };

        let (queued_rows, cancelled) = {
            let st = self.shared.library.lock();
            let existing = st.index.collection(kind, id)?;
            if existing.is_none() && !create {
                return Err(Error::NotFound(format!("{} {id}", kind.as_str())));
            }
            let old = st.index.members(kind, id)?;
            let old_set: HashSet<Id> = old.iter().copied().collect();
            report.added = new_ids
                .iter()
                .copied()
                .filter(|t| !old_set.contains(t))
                .collect();
            report.removed = old
                .iter()
                .copied()
                .filter(|t| !new_set.contains(t))
                .collect();

            let mut to_queue = Vec::new();
            for t in &usable {
                if !st.index.is_downloaded(t.id)? && st.index.queue_get(t.id)?.is_none() {
                    to_queue.push((*t).clone());
                }
            }
            // Refuse the whole collection up front rather than download half of it.
            let limit = self.shared.library.max_size_bytes();
            if limit > 0 {
                let used = st.used_bytes()? + st.index.queue_pending_bytes()?;
                let needed: u64 = to_queue.iter().map(|t| estimate_bytes(t, quality)).sum();
                if used + needed > limit {
                    return Err(Error::LimitReached {
                        used,
                        needed,
                        limit,
                    });
                }
            }
            let first_seq = st.index.next_seq()?;
            let now = now_secs();
            let row = CollectionRow {
                kind,
                id,
                title: title.to_owned(),
                picture: picture.clone(),
                meta,
                quality,
                created_at: existing.map_or(now, |e| e.created_at),
                synced_at: now,
            };
            let queue_rows: Vec<QueueRow> = to_queue
                .into_iter()
                .enumerate()
                .map(|(i, t)| QueueRow {
                    est_bytes: estimate_bytes(&t, quality),
                    track: t,
                    quality,
                    seq: first_seq + i as i64,
                    state: QueueState::Queued,
                    attempts: 0,
                    error: None,
                    explicit: false,
                })
                .collect();
            let cancelled = st.index.transaction(|ix| {
                ix.upsert_collection(&row)?;
                ix.set_members(kind, id, &new_ids)?;
                for q in &queue_rows {
                    ix.queue_insert(q)?;
                }
                let mut cancelled = Vec::new();
                for r in &report.removed {
                    if ix.is_referenced(*r)? {
                        continue;
                    }
                    if matches!(ix.queue_get(*r)?, Some(q) if !q.explicit) {
                        ix.queue_delete(*r)?;
                        cancelled.push(*r);
                    }
                }
                Ok(cancelled)
            })?;
            st.purge_orphans()?;
            st.gc_covers()?;
            (queue_rows, cancelled)
        };

        for t in &cancelled {
            self.shared.drop_job(*t);
        }
        report.queued = queued_rows.len();
        let ids: Vec<Id> = queued_rows.iter().map(|q| q.track.id).collect();
        {
            let mut s = self.shared.sched();
            for row in queued_rows {
                s.jobs.insert(row.track.id, Job::from_row(row));
            }
        }
        for track_id in ids {
            self.shared.emit(Event::TrackQueued { track_id });
        }
        {
            let st = self.shared.library.lock();
            self.shared.emit_collection(&st, kind, id);
        }
        self.shared.bump();
        let shared = self.shared.clone();
        let picture = picture.clone();
        tokio::spawn(async move { shared.ensure_cover(&picture).await });
        Ok(report)
    }

    // ---- control ----

    /// Stops every download; running ones go back to the queue (restarted from the beginning on resume).
    pub fn pause_all(&self) {
        self.shared.sched().paused_all = true;
        self.shared.signal_running(Signal::Requeue);
        self.shared.emit(Event::QueuePaused);
        self.shared.bump();
    }

    pub fn resume_all(&self) {
        self.shared.sched().paused_all = false;
        self.shared.emit(Event::QueueResumed);
        self.shared.bump();
    }

    pub fn is_paused(&self) -> bool {
        self.shared.sched().paused_all
    }

    /// Pauses one track (it stays in the queue until [`resume`](Self::resume)d).
    pub fn pause(&self, track_id: Id) -> Result<()> {
        let attempts = {
            let mut s = self.shared.sched();
            let job = s
                .jobs
                .get_mut(&track_id)
                .ok_or_else(|| Error::NotFound(format!("track {track_id} in the queue")))?;
            match job.status {
                Status::Running => {
                    if let Some(tx) = &job.signal {
                        tx.send_if_modified(|cur| {
                            let changed = *cur == Signal::Run;
                            if changed {
                                *cur = Signal::Pause;
                            }
                            changed
                        });
                    }
                    return Ok(());
                }
                Status::Queued => {
                    job.status = Status::Paused;
                    job.retry_at = None;
                    job.attempts
                }
                Status::Paused | Status::Failed => return Ok(()),
            }
        };
        self.shared
            .persist(track_id, QueueState::Paused, attempts, None);
        self.shared.emit(Event::TrackPaused { track_id });
        self.shared.bump();
        Ok(())
    }

    /// Puts a paused or failed track back in the queue (with a fresh retry budget).
    pub fn resume(&self, track_id: Id) -> Result<()> {
        {
            let mut s = self.shared.sched();
            let job = s
                .jobs
                .get_mut(&track_id)
                .ok_or_else(|| Error::NotFound(format!("track {track_id} in the queue")))?;
            if !matches!(job.status, Status::Paused | Status::Failed) {
                return Ok(());
            }
            job.status = Status::Queued;
            job.attempts = 0;
            job.error = None;
            job.retry_at = None;
        }
        self.shared.persist(track_id, QueueState::Queued, 0, None);
        self.shared.bump();
        Ok(())
    }

    /// Puts every failed track back in the queue. Returns how many.
    pub fn retry_failed(&self) -> usize {
        let failed: Vec<Id> = self
            .shared
            .sched()
            .jobs
            .iter()
            .filter(|(_, j)| j.status == Status::Failed)
            .map(|(id, _)| *id)
            .collect();
        failed.iter().filter(|id| self.resume(**id).is_ok()).count()
    }

    /// Removes a track from the queue, stopping its download. Returns whether it was queued.
    pub fn cancel(&self, track_id: Id) -> Result<bool> {
        let removed = self.shared.library.lock().index.queue_delete(track_id)?;
        let known = self.shared.drop_job(track_id);
        self.shared.bump();
        if removed || known {
            self.shared.emit_collections_of(track_id);
        }
        Ok(removed || known)
    }

    /// Cancels the queued tracks of an album/playlist (those also asked for individually stay).
    /// What is already downloaded stays too; delete the collection to remove it. Returns how many
    /// tracks were cancelled.
    pub fn cancel_collection(&self, kind: CollectionKind, id: Id) -> Result<usize> {
        let cancelled = {
            let st = self.shared.library.lock();
            st.index.transaction(|ix| {
                let mut out = Vec::new();
                for m in ix.members(kind, id)? {
                    if matches!(ix.queue_get(m)?, Some(q) if !q.explicit) {
                        ix.queue_delete(m)?;
                        out.push(m);
                    }
                }
                Ok(out)
            })?
        };
        for t in &cancelled {
            self.shared.drop_job(*t);
        }
        self.shared.bump();
        let st = self.shared.library.lock();
        self.shared.emit_collection(&st, kind, id);
        Ok(cancelled.len())
    }

    /// Empties the queue.
    pub fn cancel_all(&self) -> Result<usize> {
        let ids: Vec<Id> = self.shared.sched().jobs.keys().copied().collect();
        let mut n = 0;
        for id in ids {
            n += usize::from(self.cancel(id)?);
        }
        Ok(n)
    }

    /// Deletes a downloaded track and stops any download of it.
    pub fn delete_track(&self, track_id: Id) -> Result<bool> {
        let deleted = self.shared.library.delete_track(track_id)?;
        let known = self.shared.drop_job(track_id);
        self.shared.bump();
        Ok(deleted || known)
    }

    /// Deletes a downloaded album/playlist, stops its pending downloads and removes the files only
    /// it needed.
    pub fn delete_collection(&self, kind: CollectionKind, id: Id) -> Result<bool> {
        let Some(dropped) = self.shared.library.delete_collection_inner(kind, id)? else {
            return Ok(false);
        };
        for t in dropped {
            self.shared.drop_job(t);
        }
        self.shared.bump();
        Ok(true)
    }

    /// Moves the library to another folder (see [`Library::move_to`]). Downloads pause for the
    /// duration and restart after.
    pub async fn move_library(&self, new_root: impl Into<PathBuf>) -> Result<()> {
        self.ensure_running()?;
        let new_root = new_root.into();
        self.shared.sched().holds += 1;
        self.shared.signal_running(Signal::Requeue);
        self.shared.bump();
        self.shared.wait_no_running().await;
        let library = self.shared.library.clone();
        let result = tokio::task::spawn_blocking(move || library.move_to(&new_root))
            .await
            .unwrap_or_else(|e| Err(io::Error::other(e).into()));
        self.shared.sched().holds -= 1;
        self.shared.bump();
        result
    }

    // ---- state ----

    pub fn snapshot(&self) -> QueueSnapshot {
        let s = self.shared.sched();
        let now = Instant::now();
        let mut jobs: Vec<&Job> = s.jobs.values().collect();
        jobs.sort_by_key(|j| j.seq);
        QueueSnapshot {
            paused: s.paused_all,
            items: jobs
                .into_iter()
                .map(|j| QueueItem {
                    track: j.track.clone(),
                    quality: j.quality,
                    status: match j.status {
                        Status::Running => ItemStatus::Downloading,
                        Status::Paused => ItemStatus::Paused,
                        Status::Failed => ItemStatus::Failed,
                        Status::Queued if j.retry_at.is_some_and(|at| at > now) => {
                            ItemStatus::Waiting
                        }
                        Status::Queued => ItemStatus::Queued,
                    },
                    attempts: j.attempts,
                    bytes: j.bytes,
                    total_bytes: j.total,
                    error: j.error.clone(),
                })
                .collect(),
        }
    }

    /// Resolves once nothing is downloading or waiting to download (paused and failed tracks do
    /// not count, and a paused queue is idle).
    pub async fn wait_idle(&self) {
        let mut rx = self.shared.rev.subscribe();
        loop {
            rx.borrow_and_update();
            if self.shared.is_idle() {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    /// Stops the workers and returns once no download is running. Unfinished tracks stay queued
    /// in the index and restart with the next manager.
    pub async fn shutdown(&self) {
        self.shared.sched().shutdown = true;
        self.shared.signal_running(Signal::Requeue);
        self.shared.bump();
        self.shared.wait_no_running().await;
    }
}

struct Target<'a> {
    kind: CollectionKind,
    id: Id,
    title: &'a str,
    picture: &'a Picture,
}

/// The album/playlist as stored in the index: everything but its tracks, which live in their own table.
fn meta_of<T: serde::Serialize>(v: &T) -> Result<String> {
    let mut value = serde_json::to_value(v)?;
    if let Some(tracks) = value.get_mut("tracks") {
        *tracks = serde_json::Value::Array(Vec::new());
    }
    Ok(value.to_string())
}
