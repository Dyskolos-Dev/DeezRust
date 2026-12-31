//! What was playing, kept from one run to the next: the queue, where playback was in it and the
//! mix that feeds it, in one file that each save replaces.
//!
//! The file belongs to the account that was open, whose sign-out deletes it, and holds no secret:
//! the tokens and stream addresses of its tracks are left out, and asked for again on play.
//!
//! What comes back waits in pause: until it plays, nothing is opened, added to it or reported.
use super::session_store::write_private;
use super::{lock, Shared};
use crate::backend::BackendEvent;
use dz_core::Id;
use dz_player::{Player, QueueSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

const FILE_NAME: &str = "last-playback.json";
/// Files of another version are ignored.
const VERSION: u32 = 1;
/// Changes that come together are written together.
const TOGETHER: Duration = Duration::from_secs(1);
/// How often the position is written while music plays; less often when the queue is so long that
/// it would write more than this many bytes a second.
const POSITION_EVERY: Duration = Duration::from_secs(15);
const BYTES_PER_SEC: u64 = 50_000;
/// Closer than this to its end, a track starts over.
const END_MS: u64 = 2_000;
/// How long the player may take to say where it is; as the app closes, and otherwise.
const CLOSING: Duration = Duration::from_secs(2);
const RUNNING: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize, Deserialize)]
struct Saved {
    version: u32,
    account: Id,
    position_ms: u64,
    /// How much of the current track was heard: a listen goes on after a restart.
    heard_ms: u64,
    /// The mix that feeds the queue.
    mix: Option<String>,
    queue: QueueSnapshot,
}

impl Saved {
    /// Where to go on in the current track, and how much of it was heard already.
    fn start(&self) -> (u64, u64) {
        let current = self.queue.current.and_then(|i| self.queue.tracks.get(i));
        let end = current.map_or(0, |t| u64::from(t.duration_secs) * 1000);
        if self.position_ms == 0 || (end > 0 && self.position_ms + END_MS >= end) {
            return (0, 0);
        }
        (self.position_ms, self.heard_ms)
    }
}

/// A queue that came back and has not played yet.
#[derive(Debug, Clone, PartialEq)]
struct Waiting {
    mix: Option<String>,
    heard_ms: u64,
}

/// The listen that a queue that came back goes on with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Carried {
    pub heard_ms: u64,
    pub position_ms: u64,
}

enum Wake {
    /// Something to write soon.
    Changed,
    /// Playback went on.
    Moved,
}

/// The file, as this run knows it.
#[derive(Default)]
struct File {
    /// Whose music is saved; nobody's until an account is open.
    account: Option<Id>,
    /// What was last written, to not write it twice.
    written: Option<u64>,
    size: u64,
}

pub struct Resume {
    path: PathBuf,
    shared: Arc<Shared>,
    player: Player,
    /// Held while the file changes.
    file: Mutex<File>,
    /// The user started something since the account is open: what was saved no longer comes.
    begun: Mutex<bool>,
    waiting: Mutex<Option<Waiting>>,
    carried: Mutex<Option<Carried>>,
    heard_ms: Mutex<u64>,
    wake: Sender<Wake>,
}

impl Resume {
    /// Saves in `folder` once an account is [`open`](Self::open), on a thread of its own.
    pub fn new(folder: &Path, shared: Arc<Shared>, player: Player) -> io::Result<Arc<Self>> {
        let (wake, wakes) = mpsc::channel();
        let resume = Arc::new(Self {
            path: folder.join(FILE_NAME),
            shared,
            player,
            file: Mutex::default(),
            begun: Mutex::new(false),
            waiting: Mutex::new(None),
            carried: Mutex::new(None),
            heard_ms: Mutex::new(0),
            wake,
        });
        let weak = Arc::downgrade(&resume);
        std::thread::Builder::new()
            .name("deezrust-playback-file".into())
            .spawn(move || save_when_due(&weak, &wakes))?;
        Ok(resume)
    }

    // ---- accounts ----

    /// `account` is open: puts back what it was playing last time, unless something was started
    /// already, and saves what it plays from now on. Reads the disk.
    pub fn open(&self, account: Id) {
        let mut file = lock(&self.file);
        if file.account == Some(account) {
            return;
        }
        let saved = read(&self.path);
        *file = File {
            account: Some(account),
            ..File::default()
        };
        match saved {
            Some(saved) if saved.account == account => self.put_back(saved),
            Some(_) => remove(&self.path),
            None => {}
        }
        self.changed();
    }

    fn put_back(&self, saved: Saved) {
        // Held until all is sent to the player: what the user starts comes before, or after.
        let begun = lock(&self.begun);
        if *begun || saved.queue.tracks.is_empty() {
            return;
        }
        let (position_ms, heard_ms) = saved.start();
        if saved.queue.current.is_some() {
            *lock(&self.carried) = Some(Carried {
                heard_ms,
                position_ms,
            });
        }
        let waiting = Waiting {
            mix: saved.mix.clone(),
            heard_ms,
        };
        *lock(&self.waiting) = Some(waiting);
        self.shared.set_mix(saved.mix);
        // First, for what follows it to be understood.
        if let Some(event) = self.event() {
            self.shared.emit(event);
        }
        self.player.restore(saved.queue, position_ms);
    }

    /// The account is signed out: nothing of it stays.
    pub fn forget(&self) {
        self.leave();
        remove(&self.path);
    }

    /// Saves a last time: the app quits, or Deezer ended the session, which the same account may
    /// open again.
    pub fn close(&self) {
        self.save(CLOSING);
        self.leave();
    }

    /// Saves nothing more.
    pub fn leave(&self) {
        *lock(&self.file) = File::default();
        *lock(&self.begun) = false;
        *lock(&self.waiting) = None;
        *lock(&self.carried) = None;
    }

    // ---- what the user does ----

    /// The user adds tracks, or starts others in place of the queue (`anew`).
    pub fn begin(&self, anew: bool) {
        *lock(&self.begun) = true;
        if anew {
            self.release();
        }
    }

    // ---- what the player does ----

    /// What came back has not played yet.
    pub fn is_waiting(&self) -> bool {
        lock(&self.waiting).is_some()
    }

    /// Music plays. Returns whether it is what had come back.
    pub fn release(&self) -> bool {
        lock(&self.waiting).take().is_some()
    }

    /// What the UI must know of what came back, as long as it waits.
    pub fn event(&self) -> Option<BackendEvent> {
        let waiting = lock(&self.waiting).clone();
        waiting.map(|Waiting { mix, heard_ms }| BackendEvent::Resumed { mix, heard_ms })
    }

    /// The listen that the track just announced goes on with, once.
    pub fn carried(&self) -> Option<Carried> {
        lock(&self.carried).take()
    }

    pub fn heard(&self, ms: u64) {
        *lock(&self.heard_ms) = ms;
    }

    /// Another track, another queue, a pause…
    pub fn changed(&self) {
        let _ = self.wake.send(Wake::Changed);
    }

    /// Music goes on.
    pub fn moved(&self) {
        let _ = self.wake.send(Wake::Moved);
    }

    // ---- the file ----

    /// Writes what plays now, if it is not already: nothing at all when nothing does.
    pub fn save_now(&self) {
        self.save(CLOSING);
    }

    fn save(&self, limit: Duration) {
        let mut file = lock(&self.file);
        let Some(account) = file.account else {
            return;
        };
        // What the user just did counts, and what comes back must have.
        if !self.player.settle(limit) {
            tracing::warn!("what plays is not saved: the player is busy");
            return;
        }
        let status = self.player.status();
        let mut queue = status.queue;
        if queue.tracks.is_empty() {
            file.written = None;
            remove(&self.path);
            return;
        }
        let current = queue.current.and_then(|i| queue.tracks.get(i));
        // The queue moves on a little before the next track is heard.
        let same = current.map(|t| t.id) == status.track.map(|t| t.id);
        let (position_ms, heard_ms) = if same {
            (status.position_ms, *lock(&self.heard_ms))
        } else {
            (0, 0)
        };
        for track in &mut queue.tracks {
            track.track_token = None;
        }
        let saved = Saved {
            version: VERSION,
            account,
            position_ms,
            heard_ms,
            mix: self.shared.mix().map(|m| m.id),
            queue,
        };
        if let Err(e) = write(&self.path, &saved, &mut file) {
            tracing::warn!("what plays is not saved: {e}");
        }
    }

    fn position_every(&self) -> Duration {
        let size = lock(&self.file).size;
        POSITION_EVERY.max(Duration::from_secs(size / BYTES_PER_SEC))
    }
}

/// Saves for as long as the [`Resume`] lives.
fn save_when_due(resume: &Weak<Resume>, wakes: &Receiver<Wake>) {
    let mut last = Instant::now();
    let mut due: Option<Instant> = None;
    loop {
        let wake = match due {
            Some(at) => wakes.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => wakes.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let wanted = match wake {
            Ok(Wake::Changed) => Instant::now() + TOGETHER,
            Ok(Wake::Moved) if due.is_some() => continue,
            Ok(Wake::Moved) => match resume.upgrade() {
                Some(resume) => last + resume.position_every(),
                None => return,
            },
            Err(RecvTimeoutError::Timeout) => {
                let Some(resume) = resume.upgrade() else {
                    return;
                };
                resume.save(RUNNING);
                (last, due) = (Instant::now(), None);
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        due = Some(due.map_or(wanted, |due| due.min(wanted)));
    }
}

/// What was saved; `None` when there is nothing that this version can use.
fn read(path: &Path) -> Option<Saved> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!("cannot read what was playing: {e}");
            }
            return None;
        }
    };
    match serde_json::from_slice::<Saved>(&bytes) {
        Ok(saved) if saved.version == VERSION => Some(saved),
        Ok(saved) => {
            tracing::warn!("what was playing is from version {}", saved.version);
            None
        }
        Err(e) => {
            tracing::warn!("what was playing is unusable: {e}");
            None
        }
    }
}

fn write(path: &Path, saved: &Saved, file: &mut File) -> io::Result<()> {
    let bytes = serde_json::to_vec(saved)?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    let written = Some(hasher.finish());
    if file.written == written {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    write_private(&tmp, &bytes)?;
    std::fs::rename(&tmp, path)?;
    (file.written, file.size) = (written, bytes.len() as u64);
    Ok(())
}

fn remove(path: &Path) {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            tracing::warn!("cannot remove what was playing: {e}");
        }
        _ => {}
    }
}
