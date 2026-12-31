//! The public handle: commands in over a channel, events out to every subscriber.
use crate::dsp::{EqPreset, EQ_PRESETS};
use crate::engine::{Command, Engine};
use crate::error::{PlayerError, Result};
use crate::output::{output_devices, OutputDevice, OutputKind};
use crate::queue::{QueueSnapshot, RepeatMode};
use crate::source::SourceProvider;
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use dz_core::model::Track;
use dz_core::settings::Audio;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlaybackState {
    #[default]
    Stopped,
    Playing,
    Paused,
    /// Playing, but waiting for data (the source is opening or the network is slow).
    Buffering,
}

/// What the player tells the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// The audible track changed (sent when it actually starts being heard). `index` is its
    /// position in the queue.
    TrackChanged {
        track: Option<Track>,
        index: Option<usize>,
    },
    StateChanged(PlaybackState),
    /// About 4 times a second while playing, and after seeks and track changes.
    Position {
        position_ms: u64,
        duration_ms: Option<u64>,
    },
    QueueChanged(QueueSnapshot),
    /// `volume` is the slider value (0..=1), before the perceptual curve.
    VolumeChanged {
        volume: f32,
        muted: bool,
    },
    /// A track failed (it is skipped) or the output had a problem.
    Error {
        track: Option<Track>,
        message: String,
    },
    /// Nothing follows the current track. Sent once per track, up to ≈ 20 s before it ends
    /// (or when it ends): append tracks then (radio, Flow) and playback continues seamlessly.
    EndOfQueue,
    /// Playback moved to this output device.
    DeviceChanged {
        name: String,
    },
}

/// A snapshot of the player, kept up to date from the events.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayerStatus {
    pub state: PlaybackState,
    pub track: Option<Track>,
    pub index: Option<usize>,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub queue: QueueSnapshot,
    pub volume: f32,
    pub muted: bool,
    pub device: Option<String>,
}

/// Fans events out to subscribers and keeps the status snapshot.
#[derive(Default)]
pub(crate) struct Hub {
    subscribers: Mutex<Vec<Sender<PlayerEvent>>>,
    status: Mutex<PlayerStatus>,
}

impl Hub {
    pub(crate) fn emit(&self, event: PlayerEvent) {
        {
            let mut s = self.status.lock();
            match &event {
                PlayerEvent::TrackChanged { track, index } => {
                    s.track = track.clone();
                    s.index = *index;
                }
                PlayerEvent::StateChanged(state) => s.state = *state,
                PlayerEvent::Position {
                    position_ms,
                    duration_ms,
                } => {
                    s.position_ms = *position_ms;
                    s.duration_ms = *duration_ms;
                }
                PlayerEvent::QueueChanged(q) => s.queue = q.clone(),
                PlayerEvent::VolumeChanged { volume, muted } => {
                    s.volume = *volume;
                    s.muted = *muted;
                }
                PlayerEvent::DeviceChanged { name } => s.device = Some(name.clone()),
                PlayerEvent::Error { .. } | PlayerEvent::EndOfQueue => {}
            }
        }
        self.subscribers
            .lock()
            .retain(|tx| tx.send(event.clone()).is_ok());
    }
}

struct Inner {
    tx: Sender<Command>,
    hub: Arc<Hub>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(t) = self.thread.lock().take() {
            let _ = t.join();
        }
    }
}

/// The playback engine handle. Cheap to clone and usable from any thread; playback stops when
/// the last clone is dropped.
#[derive(Clone)]
pub struct Player {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").finish_non_exhaustive()
    }
}

impl Player {
    /// A player on the system's audio output.
    pub fn new(provider: Arc<dyn SourceProvider>, settings: Audio) -> Result<Self> {
        Self::with_output(provider, settings, OutputKind::Device)
    }

    /// A player on the given output (the null output for tests or headless use).
    pub fn with_output(
        provider: Arc<dyn SourceProvider>,
        settings: Audio,
        output: OutputKind,
    ) -> Result<Self> {
        let (tx, rx) = unbounded();
        let hub = Arc::new(Hub::default());
        {
            let mut s = hub.status.lock();
            s.volume = settings.volume.clamp(0.0, 1.0);
        }
        let engine_hub = hub.clone();
        let thread = std::thread::Builder::new()
            .name("dz-player".into())
            .spawn(move || Engine::new(provider, settings, output, rx, engine_hub).run())?;
        Ok(Self {
            inner: Arc::new(Inner {
                tx,
                hub,
                thread: Mutex::new(Some(thread)),
            }),
        })
    }

    fn send(&self, cmd: Command) {
        if self.inner.tx.send(cmd).is_err() {
            tracing::warn!("{}", PlayerError::Stopped);
        }
    }

    /// A new channel receiving every event from now on. Drop it to unsubscribe.
    pub fn subscribe(&self) -> Receiver<PlayerEvent> {
        let (tx, rx) = unbounded();
        self.inner.hub.subscribers.lock().push(tx);
        rx
    }

    /// The current state, as the last events described it.
    pub fn status(&self) -> PlayerStatus {
        self.inner.hub.status.lock().clone()
    }

    pub fn play(&self) {
        self.send(Command::Play);
    }

    pub fn pause(&self) {
        self.send(Command::Pause);
    }

    pub fn toggle(&self) {
        self.send(Command::Toggle);
    }

    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    pub fn seek(&self, position_ms: u64) {
        self.send(Command::Seek(position_ms));
    }

    pub fn next(&self) {
        self.send(Command::Next);
    }

    /// Back to the previous track, or to the start of this one when past 3 s.
    pub fn previous(&self) {
        self.send(Command::Previous);
    }

    /// Plays the queue entry at `index`.
    pub fn play_index(&self, index: usize) {
        self.send(Command::PlayIndex(index));
    }

    /// Volume slider, 0..=1 (a perceptual curve is applied).
    pub fn set_volume(&self, volume: f32) {
        self.send(Command::SetVolume(volume));
    }

    pub fn set_muted(&self, muted: bool) {
        self.send(Command::SetMuted(Some(muted)));
    }

    pub fn toggle_mute(&self) {
        self.send(Command::SetMuted(None));
    }

    /// Replaces the queue and starts playing `tracks[start]`.
    pub fn set_queue(&self, tracks: Vec<Track>, start: usize) {
        self.send(Command::SetQueue { tracks, start });
    }

    /// Puts a queue back as it was, in place of the current one, paused `position_ms` into its
    /// current track. No source is opened before playback goes on.
    pub fn restore(&self, queue: QueueSnapshot, position_ms: u64) {
        self.send(Command::Restore {
            queue: Box::new(queue),
            position_ms,
        });
    }

    /// Waits until every command given so far was carried out: [`status`](Self::status) then
    /// tells what they led to. False when that takes longer than `limit`.
    pub fn settle(&self, limit: Duration) -> bool {
        let (tx, rx) = bounded(1);
        self.send(Command::Settle(tx));
        rx.recv_timeout(limit).is_ok()
    }

    pub fn append(&self, tracks: Vec<Track>) {
        self.send(Command::Append(tracks));
    }

    /// Inserts tracks right after the current one.
    pub fn play_next(&self, tracks: Vec<Track>) {
        self.send(Command::PlayNext(tracks));
    }

    pub fn remove(&self, index: usize) {
        self.send(Command::Remove(index));
    }

    /// Moves a queue entry; `to` is its index after the move. Indices out of range are ignored.
    pub fn move_track(&self, from: usize, to: usize) {
        self.send(Command::Move { from, to });
    }

    /// Removes what comes after the current track, which goes on.
    pub fn clear_upcoming(&self) {
        self.send(Command::ClearUpcoming);
    }

    pub fn clear_queue(&self) {
        self.send(Command::Clear);
    }

    /// Shuffle keeps the current track playing; turning it off restores the original order.
    pub fn set_shuffle(&self, on: bool) {
        self.send(Command::SetShuffle(on));
    }

    pub fn set_repeat(&self, mode: RepeatMode) {
        self.send(Command::SetRepeat(mode));
    }

    /// Applies audio settings live: volume, EQ, crossfade, gapless, normalisation, device.
    pub fn set_audio_settings(&self, settings: Audio) {
        self.send(Command::SetAudio(Box::new(settings)));
    }

    /// Switches the output device (None: follow the system default) without losing position.
    pub fn set_output_device(&self, name: Option<String>) {
        self.send(Command::SetDevice(name));
    }

    /// The output devices available now.
    pub fn output_devices() -> Result<Vec<OutputDevice>> {
        output_devices()
    }

    /// The built-in EQ presets.
    pub fn eq_presets() -> &'static [EqPreset] {
        &EQ_PRESETS
    }
}
