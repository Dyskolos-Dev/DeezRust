//! The engine thread: runs the commands, keeps the queue, mixes the tracks' decoded audio
//! (gapless joins, crossfades), runs the DSP and feeds the output ring. It never blocks on a
//! source or on the device: sources are opened and decoded on their own threads
//! ([`TrackStream`]), and the device callback only reads the ring.
use crate::dsp::{db_to_linear, equal_power, normalization_gain_db, perceptual_volume};
use crate::dsp::{Equalizer10, Limiter};
use crate::output::{
    Backend, CpalOutput, NullBackend, OutputEvent, OutputKind, OutputShared, Sink,
};
use crate::player::{Hub, PlaybackState, PlayerEvent};
use crate::queue::{Queue, QueueSnapshot, RepeatMode};
use crate::source::SourceProvider;
use crate::stream::{StreamMsg, TrackStream};
use crossbeam_channel::{select, unbounded, Receiver, Sender};
use dz_core::model::Track;
use dz_core::settings::Audio;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Audio queued for the device, in seconds: also the latency of EQ and crossfade changes.
const RING_SECS: f64 = 0.2;
/// Frames mixed per step.
const BLOCK: usize = 1024;
/// The next track is opened this long before the current one ends (plus the crossfade).
const PRELOAD_SECS: u64 = 20;
/// Shorter crossfades are not worth it: join gaplessly instead.
const MIN_FADE_SECS: f64 = 0.1;
pub(crate) const MAX_CROSSFADE_SECS: f32 = 12.0;
/// `previous` restarts the track past this point.
const RESTART_THRESHOLD_MS: u64 = 3000;
const POSITION_INTERVAL: Duration = Duration::from_millis(250);
const DEVICE_RETRY: Duration = Duration::from_secs(2);

pub(crate) enum Command {
    Play,
    Pause,
    Toggle,
    Stop,
    Seek(u64),
    Next,
    Previous,
    PlayIndex(usize),
    SetVolume(f32),
    /// None: toggle.
    SetMuted(Option<bool>),
    SetQueue {
        tracks: Vec<Track>,
        start: usize,
    },
    /// Puts a queue back, paused.
    Restore {
        queue: Box<QueueSnapshot>,
        position_ms: u64,
    },
    /// Answers once the commands before it are done.
    Settle(Sender<()>),
    Append(Vec<Track>),
    PlayNext(Vec<Track>),
    Remove(usize),
    Move {
        from: usize,
        to: usize,
    },
    /// Removes what comes after the current track.
    ClearUpcoming,
    Clear,
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    SetAudio(Box<Audio>),
    SetDevice(Option<String>),
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    Playing,
    Paused,
    Stopped,
}

/// One track being played or pre-loaded.
struct Layer {
    play_id: u64,
    uid: u64,
    track: Arc<Track>,
    stream: TrackStream,
    ready: bool,
    buf: VecDeque<f32>,
    /// Track position (frames at the output rate) of the first buffered frame.
    pos: u64,
    total: Option<u64>,
    ended: bool,
    failed: Option<String>,
    gain: f32,
}

impl Layer {
    /// Takes the decoder's messages until `frames` frames are buffered.
    fn pump(&mut self, frames: usize) {
        while self.buf.len() / 2 < frames.max(1) {
            match self.stream.try_recv() {
                None => break,
                Some(StreamMsg::Ready { total_frames }) => {
                    self.ready = true;
                    if total_frames.is_some() {
                        self.total = total_frames;
                    }
                }
                Some(StreamMsg::Chunk { start, samples }) => {
                    self.ready = true;
                    if self.buf.is_empty() {
                        self.pos = start;
                    }
                    self.buf.extend(samples);
                }
                Some(StreamMsg::End) => {
                    self.ended = true;
                    break;
                }
                Some(StreamMsg::Failed(e)) => {
                    self.failed = Some(e);
                    break;
                }
            }
        }
    }

    fn available(&self) -> usize {
        self.buf.len() / 2
    }

    fn drained(&self) -> bool {
        self.ended && self.buf.is_empty()
    }

    /// Moves `n` frames (gain applied) into `out`.
    fn read(&mut self, n: usize, out: &mut [f32]) {
        for (o, s) in out[..n * 2].iter_mut().zip(self.buf.drain(..n * 2)) {
            *o = s * self.gain;
        }
        self.pos += n as u64;
    }

    fn seek(&mut self, ms: u64, rate: u32) {
        self.stream.seek(ms, rate);
        self.buf.clear();
        self.ended = false;
        self.failed = None;
        self.pos = ms * rate as u64 / 1000;
    }
}

struct Fade {
    pos: u64,
    len: u64,
}

/// "From ring frame `at` on, the audio is `track` at position `pos`."
struct Marker {
    at: u64,
    play_id: u64,
    uid: u64,
    track: Arc<Track>,
    pos: u64,
    total: Option<u64>,
}

pub(crate) struct Engine {
    provider: Arc<dyn SourceProvider>,
    cmds: Receiver<Command>,
    hub: Arc<Hub>,
    out_tx: Sender<OutputEvent>,
    out_rx: Receiver<OutputEvent>,
    backend: Box<dyn Backend>,
    shared: Arc<OutputShared>,
    producer: Option<rtrb::Producer<f32>>,
    rate: u32,
    device_retry_at: Option<Instant>,
    output_error_sent: bool,
    on_fallback: bool,
    settings: Audio,
    muted: bool,
    queue: Queue,
    intent: Intent,
    /// Paused since the queue was put back: nothing is opened until it plays.
    held: bool,
    reported: PlaybackState,
    cur: Option<Layer>,
    next: Option<Layer>,
    fading: Option<(Layer, Fade)>,
    eq: Equalizer10,
    limiter: Limiter,
    written: u64,
    markers: VecDeque<Marker>,
    /// (queue uid, play id; 0 when stopped) of the track the UI shows.
    audible: Option<(u64, u64)>,
    /// Where the current track starts when it is (re)opened.
    resume_ms: u64,
    last_position: Instant,
    eoq_sent_for: Option<u64>,
    /// Stopped (or stopping) because the queue ran out.
    at_end: bool,
    /// No more audio to mix: stop once the ring has played out.
    draining: bool,
    failures: usize,
    next_play_id: u64,
    exclusive_warned: bool,
    mix: Vec<f32>,
    side: Vec<f32>,
}

impl Engine {
    pub(crate) fn new(
        provider: Arc<dyn SourceProvider>,
        settings: Audio,
        output: OutputKind,
        cmds: Receiver<Command>,
        hub: Arc<Hub>,
    ) -> Self {
        let backend: Box<dyn Backend> = match output {
            OutputKind::Device => Box::new(CpalOutput::new()),
            OutputKind::Null(cfg) => Box::new(NullBackend::new(cfg)),
        };
        let (out_tx, out_rx) = unbounded();
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x5EED);
        let mut engine = Self {
            provider,
            cmds,
            hub,
            out_tx,
            out_rx,
            backend,
            shared: OutputShared::new(),
            producer: None,
            rate: 48_000,
            device_retry_at: None,
            output_error_sent: false,
            on_fallback: false,
            settings: Audio::default(),
            muted: false,
            queue: Queue::new(seed),
            intent: Intent::Stopped,
            held: false,
            reported: PlaybackState::Stopped,
            cur: None,
            next: None,
            fading: None,
            eq: Equalizer10::new(48_000),
            limiter: Limiter::new(48_000),
            written: 0,
            markers: VecDeque::new(),
            audible: None,
            resume_ms: 0,
            last_position: Instant::now(),
            eoq_sent_for: None,
            at_end: false,
            draining: false,
            failures: 0,
            next_play_id: 1,
            exclusive_warned: false,
            mix: vec![0.0; BLOCK * 2],
            side: vec![0.0; BLOCK * 2],
        };
        engine.apply_settings(settings, true);
        engine
    }

    pub(crate) fn run(mut self) {
        self.open_output();
        loop {
            let timeout = if self.intent == Intent::Playing {
                Duration::from_millis(4)
            } else {
                Duration::from_millis(40)
            };
            let mut quit = false;
            select! {
                recv(self.cmds) -> cmd => match cmd {
                    Ok(cmd) => quit = !self.handle(cmd),
                    Err(_) => quit = true,
                },
                recv(self.out_rx) -> ev => if let Ok(ev) = ev {
                    self.on_output_event(ev);
                },
                default(timeout) => {}
            }
            while !quit {
                match self.cmds.try_recv() {
                    Ok(cmd) => quit = !self.handle(cmd),
                    Err(crossbeam_channel::TryRecvError::Empty) => break,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => quit = true,
                }
            }
            if quit {
                break;
            }
            self.tick();
        }
        self.drop_layers();
        self.backend.close();
    }

    fn emit(&self, event: PlayerEvent) {
        self.hub.emit(event);
    }

    // ----- commands -------------------------------------------------------------------------

    /// Returns false to shut down.
    fn handle(&mut self, cmd: Command) -> bool {
        match cmd {
            Command::Play => self.play(),
            Command::Pause => {
                if self.intent == Intent::Playing {
                    self.set_intent(Intent::Paused);
                }
            }
            Command::Toggle => {
                if self.intent == Intent::Playing {
                    self.set_intent(Intent::Paused);
                } else {
                    self.play();
                }
            }
            Command::Stop => self.stop(),
            Command::Seek(ms) => self.seek(ms),
            Command::Next => self.next(),
            Command::Previous => self.previous(),
            Command::PlayIndex(i) => {
                if self.queue.jump(i).is_some() {
                    self.start_current(0);
                    self.set_intent(Intent::Playing);
                    self.emit_queue();
                }
            }
            Command::SetVolume(v) => {
                self.settings.volume = if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.apply_volume();
            }
            Command::SetMuted(m) => {
                self.muted = m.unwrap_or(!self.muted);
                self.apply_volume();
            }
            Command::SetQueue { tracks, start } => {
                self.queue.set(tracks, start);
                self.emit_queue();
                if self.queue.is_empty() {
                    self.stop();
                } else {
                    self.start_current(0);
                    self.set_intent(Intent::Playing);
                }
            }
            Command::Restore { queue, position_ms } => {
                self.queue.restore(*queue);
                self.emit_queue();
                if self.queue.is_empty() {
                    self.stop();
                } else {
                    self.held = true;
                    self.start_current(position_ms);
                    self.set_intent(Intent::Paused);
                }
            }
            Command::Settle(done) => {
                let _ = done.send(());
            }
            Command::Append(tracks) => {
                self.queue.append(tracks);
                self.continue_after_end();
                self.emit_queue();
            }
            Command::PlayNext(tracks) => {
                self.queue.insert_next(tracks);
                self.continue_after_end();
                self.emit_queue();
            }
            Command::Remove(i) => {
                if let Some(was_current) = self.queue.remove(i) {
                    if was_current {
                        if self.queue.current().is_some() && self.intent != Intent::Stopped {
                            self.start_current(0);
                        } else {
                            self.stop();
                        }
                    }
                    self.emit_queue();
                }
            }
            Command::Move { from, to } => {
                if self.queue.move_item(from, to) {
                    // The last track is still heard: what now follows it plays, as with tracks
                    // added then. Once stopped, moving does not start the music.
                    if self.draining {
                        self.continue_after_end();
                    }
                    self.emit_queue();
                }
            }
            Command::ClearUpcoming => {
                if self.queue.clear_upcoming() {
                    self.emit_queue();
                }
            }
            Command::Clear => {
                self.queue.clear();
                self.stop();
                self.emit_queue();
            }
            Command::SetShuffle(on) => {
                self.queue.set_shuffle(on);
                self.emit_queue();
            }
            Command::SetRepeat(mode) => {
                self.queue.set_repeat(mode);
                self.emit_queue();
            }
            Command::SetAudio(a) => self.apply_settings(*a, false),
            Command::SetDevice(name) => {
                let mut a = self.settings.clone();
                a.output_device = name;
                self.apply_settings(a, false);
            }
            Command::Shutdown => return false,
        }
        true
    }

    fn set_intent(&mut self, intent: Intent) {
        self.intent = intent;
        self.held &= intent != Intent::Playing;
        self.shared.set_paused(intent != Intent::Playing);
        self.update_state();
    }

    fn play(&mut self) {
        if self.intent == Intent::Playing {
            return;
        }
        if self.at_end || self.queue.current().is_none() {
            self.at_end = false;
            self.draining = false;
            if self.queue.advance(false).is_none() && self.queue.jump(0).is_none() {
                return;
            }
            self.resume_ms = 0;
            self.emit_queue();
        }
        self.set_intent(Intent::Playing);
    }

    fn stop(&mut self) {
        self.drop_layers();
        self.flush();
        self.resume_ms = 0;
        self.draining = false;
        self.set_intent(Intent::Stopped);
        self.update_audible(true);
    }

    fn seek(&mut self, ms: u64) {
        let rate = self.rate;
        self.fading = None;
        match self.cur.as_mut() {
            Some(cur) => {
                // Learn the duration if the decoder has reported it (for the clamp below).
                cur.pump(1);
                let ms = match cur.total {
                    Some(t) => ms.min(t * 1000 / rate as u64),
                    None => ms,
                };
                cur.seek(ms, rate);
                let marker = Marker {
                    at: self.written,
                    play_id: cur.play_id,
                    uid: cur.uid,
                    track: cur.track.clone(),
                    pos: cur.pos,
                    total: cur.total,
                };
                self.flush();
                self.markers.push_back(marker);
            }
            None => {
                self.resume_ms = ms;
                if self.draining || self.at_end {
                    // Seeking back into the last track after the queue ended.
                    self.draining = false;
                    self.at_end = false;
                }
            }
        }
        self.update_audible(true);
    }

    fn next(&mut self) {
        match self.queue.advance(false) {
            Some(_) => {
                self.start_current(0);
                if self.intent == Intent::Stopped {
                    self.set_intent(Intent::Playing);
                }
                self.emit_queue();
            }
            None => {
                let pid = self.cur.as_ref().map(|c| c.play_id);
                if pid.is_none() || self.eoq_sent_for != pid {
                    self.eoq_sent_for = pid;
                    self.emit(PlayerEvent::EndOfQueue);
                }
                self.stop();
                self.at_end = true;
            }
        }
    }

    fn previous(&mut self) {
        if self.position_ms() > RESTART_THRESHOLD_MS || self.queue.go_previous().is_none() {
            if self.cur.is_some() {
                self.seek(0);
            } else {
                self.start_current(0);
            }
        } else {
            self.start_current(0);
            if self.intent == Intent::Stopped {
                self.set_intent(Intent::Playing);
            }
            self.emit_queue();
        }
    }

    /// After the queue ran out, tracks were added: go on with them.
    fn continue_after_end(&mut self) {
        if self.at_end && self.queue.advance(false).is_some() {
            self.at_end = false;
            self.draining = false;
            self.resume_ms = 0;
            self.drop_layers();
            if self.intent != Intent::Playing {
                self.flush();
                self.set_intent(Intent::Playing);
            }
        }
    }

    /// Drops what is playing; the queue's current entry starts at `ms` on the next tick.
    fn start_current(&mut self, ms: u64) {
        self.drop_layers();
        self.flush();
        self.resume_ms = ms;
        self.draining = false;
        self.at_end = false;
        self.failures = 0;
        self.update_audible(true);
    }

    fn drop_layers(&mut self) {
        self.cur = None;
        self.next = None;
        self.fading = None;
    }

    /// Discards the audio queued for the device.
    fn flush(&mut self) {
        self.shared.flush_to(self.written);
        self.markers.clear();
        self.limiter.reset();
    }

    fn emit_queue(&self) {
        self.emit(PlayerEvent::QueueChanged(self.queue.snapshot()));
    }

    fn apply_volume(&mut self) {
        let amp = if self.muted {
            0.0
        } else {
            perceptual_volume(self.settings.volume)
        };
        self.shared.set_volume(amp);
        self.emit(PlayerEvent::VolumeChanged {
            volume: self.settings.volume,
            muted: self.muted,
        });
    }

    fn apply_settings(&mut self, mut new: Audio, initial: bool) {
        new.volume = if new.volume.is_finite() {
            new.volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        new.crossfade_secs = if new.crossfade_secs.is_finite() {
            new.crossfade_secs.clamp(0.0, MAX_CROSSFADE_SECS)
        } else {
            0.0
        };
        let device_changed = new.output_device != self.settings.output_device;
        let volume_changed = new.volume != self.settings.volume;
        let normalize_changed = new.normalize != self.settings.normalize;
        if new.exclusive_mode && !self.exclusive_warned {
            self.exclusive_warned = true;
            tracing::warn!(
                "exclusive mode is not supported by the output backend: shared mode used"
            );
        }
        self.eq.configure(&new.equalizer);
        self.settings = new;
        if initial || volume_changed {
            self.apply_volume();
        }
        if normalize_changed {
            let gain = |l: &mut Layer, normalize: bool| {
                l.gain = layer_gain(&l.track, normalize);
            };
            let n = self.settings.normalize;
            if let Some(l) = self.cur.as_mut() {
                gain(l, n);
            }
            if let Some(l) = self.next.as_mut() {
                gain(l, n);
            }
            if let Some((l, _)) = self.fading.as_mut() {
                gain(l, n);
            }
        }
        if device_changed && !initial {
            self.reopen_output();
        }
    }

    // ----- output ---------------------------------------------------------------------------

    fn open_output(&mut self) -> bool {
        let wanted = self.settings.output_device.clone();
        let params = match self.backend.prepare(wanted.as_deref()) {
            Ok(p) => {
                self.on_fallback = false;
                p
            }
            Err(e) if wanted.is_some() => match self.backend.prepare(None) {
                Ok(p) => {
                    if !self.on_fallback {
                        self.emit(PlayerEvent::Error {
                            track: None,
                            message: format!("{e}; using the default device"),
                        });
                    }
                    self.on_fallback = true;
                    p
                }
                Err(e) => return self.output_failed(e.to_string()),
            },
            Err(e) => return self.output_failed(e.to_string()),
        };
        let rate = params.sample_rate.max(1);
        let cap = ((rate as f64 * RING_SECS) as usize).max(BLOCK * 2) * 2;
        let (producer, consumer) = rtrb::RingBuffer::new(cap);
        self.shared.reset_counters();
        self.written = 0;
        self.markers.clear();
        let sink = Sink::new(consumer, self.shared.clone(), rate);
        if let Err(e) = self.backend.start(sink, self.out_tx.clone()) {
            return self.output_failed(e.to_string());
        }
        self.producer = Some(producer);
        if rate != self.rate {
            self.rate = rate;
            self.eq.set_sample_rate(rate);
            self.limiter.set_sample_rate(rate);
        }
        self.limiter.reset();
        self.device_retry_at = None;
        self.output_error_sent = false;
        self.emit(PlayerEvent::DeviceChanged {
            name: params.device_name,
        });
        true
    }

    fn output_failed(&mut self, message: String) -> bool {
        self.producer = None;
        self.backend.close();
        self.device_retry_at = Some(Instant::now() + DEVICE_RETRY);
        if !self.output_error_sent {
            self.output_error_sent = true;
            self.emit(PlayerEvent::Error {
                track: None,
                message,
            });
        }
        false
    }

    /// Reopens the output (device switch, unplug, default change), keeping the position.
    fn reopen_output(&mut self) {
        let pos_ms = self.position_ms();
        let old_rate = self.rate as u64;
        self.fading = None;
        self.backend.close();
        self.producer = None;
        if self.open_output() {
            let rate = self.rate;
            let rescale = |t: Option<u64>| t.map(|t| t * rate as u64 / old_rate.max(1));
            if let Some(cur) = self.cur.as_mut() {
                cur.seek(pos_ms, rate);
                cur.total = rescale(cur.total);
                self.markers.push_back(Marker {
                    at: 0,
                    play_id: cur.play_id,
                    uid: cur.uid,
                    track: cur.track.clone(),
                    pos: cur.pos,
                    total: cur.total,
                });
            } else if self.queue.current().is_some() {
                self.resume_ms = pos_ms;
            }
            if let Some(next) = self.next.as_mut() {
                next.seek(0, rate);
                next.total = rescale(next.total);
            }
        } else {
            // Re-opened from `resume_ms` once a device is back.
            if self.cur.is_some() {
                self.resume_ms = pos_ms;
            }
            self.cur = None;
            self.next = None;
        }
    }

    fn on_output_event(&mut self, event: OutputEvent) {
        match event {
            OutputEvent::Lost(why) => {
                tracing::info!("audio output lost ({why}): reopening");
                self.reopen_output();
            }
            OutputEvent::Error(message) => self.emit(PlayerEvent::Error {
                track: None,
                message,
            }),
        }
    }

    fn maintain_output(&mut self) {
        let due = self.device_retry_at.is_some_and(|t| Instant::now() >= t);
        if !due {
            return;
        }
        if self.producer.is_none() {
            self.reopen_output();
        } else if self.on_fallback {
            // Back on the chosen device as soon as it is plugged in again.
            let back = self
                .settings
                .output_device
                .as_deref()
                .is_some_and(|name| self.backend.device_exists(name));
            if back {
                self.reopen_output();
            } else {
                self.device_retry_at = Some(Instant::now() + DEVICE_RETRY);
            }
        } else {
            self.device_retry_at = None;
        }
    }

    // ----- mixing ---------------------------------------------------------------------------

    fn tick(&mut self) {
        if self.on_fallback && self.device_retry_at.is_none() {
            self.device_retry_at = Some(Instant::now() + DEVICE_RETRY);
        }
        self.maintain_output();
        if self.intent != Intent::Stopped && !self.held {
            self.ensure_current();
        }
        if self.intent == Intent::Playing {
            self.sync_next();
            self.fill();
        }
        self.update_audible(false);
    }

    fn crossfade_frames(&self) -> u64 {
        (self.settings.crossfade_secs as f64 * self.rate as f64) as u64
    }

    fn spawn_layer(&mut self, uid: u64, track: Track, start_ms: u64) -> Layer {
        let play_id = self.next_play_id;
        self.next_play_id += 1;
        let rate = self.rate;
        let total = (track.duration_secs > 0).then(|| track.duration_secs as u64 * rate as u64);
        let gain = layer_gain(&track, self.settings.normalize);
        let stream = TrackStream::spawn(
            self.provider.clone(),
            track.clone(),
            rate,
            start_ms,
            self.settings.gapless,
        );
        Layer {
            play_id,
            uid,
            track: Arc::new(track),
            stream,
            ready: false,
            buf: VecDeque::with_capacity(BLOCK * 8),
            pos: start_ms * rate as u64 / 1000,
            total,
            ended: false,
            failed: None,
            gain,
        }
    }

    fn ensure_current(&mut self) {
        if self.cur.is_some() || self.draining || self.at_end || self.producer.is_none() {
            return;
        }
        let Some(entry) = self.queue.current() else {
            return;
        };
        let (uid, track) = (entry.uid, entry.track.clone());
        let ms = std::mem::take(&mut self.resume_ms);
        let layer = self.spawn_layer(uid, track, ms);
        self.markers.push_back(Marker {
            at: self.written,
            play_id: layer.play_id,
            uid,
            track: layer.track.clone(),
            pos: layer.pos,
            total: layer.total,
        });
        self.cur = Some(layer);
    }

    /// Keeps the pre-loaded next track in line with the queue, and opens it in time.
    fn sync_next(&mut self) {
        let expected = self
            .queue
            .peek_next(true)
            .and_then(|i| self.queue.get(i))
            .map(|e| (e.uid, e.track.clone()));
        if let Some(n) = &self.next {
            if expected.as_ref().map(|e| e.0) != Some(n.uid) {
                self.next = None;
            }
        }
        let xfade = self.crossfade_frames();
        let Some(cur) = &self.cur else {
            return;
        };
        if !cur.ready || cur.failed.is_some() {
            return;
        }
        let near_end = match cur.total {
            Some(t) => t.saturating_sub(cur.pos) <= xfade + PRELOAD_SECS * self.rate as u64,
            None => true,
        };
        if !near_end {
            return;
        }
        let pid = cur.play_id;
        match expected {
            Some((uid, track)) => {
                if self.next.is_none() && (self.settings.gapless || xfade > 0) {
                    self.next = Some(self.spawn_layer(uid, track, 0));
                }
            }
            None => {
                if self.eoq_sent_for != Some(pid) {
                    self.eoq_sent_for = Some(pid);
                    self.emit(PlayerEvent::EndOfQueue);
                }
            }
        }
    }

    fn fill(&mut self) {
        loop {
            let Some(free) = self.producer.as_ref().map(|p| p.slots() / 2) else {
                return;
            };
            if free < BLOCK / 2 {
                return;
            }
            let n = free.min(BLOCK);
            let got = self.render(n);
            if got == 0 {
                return;
            }
            let buf = &mut self.mix[..got * 2];
            self.eq.process(buf);
            self.limiter.process(buf);
            if let Some(p) = self.producer.as_mut() {
                if p.push_entire_slice(buf).is_err() {
                    tracing::error!("output ring overflow");
                }
            }
            self.written += got as u64;
        }
    }

    /// Frames until the crossfade must start, if one is planned and not yet started.
    fn frames_until_fade(&self) -> Option<usize> {
        let xlen = self.crossfade_frames();
        let cur = self.cur.as_ref()?;
        let next = self.next.as_ref()?;
        if xlen == 0 || !next.ready || next.failed.is_some() {
            return None;
        }
        let remaining = cur.total?.saturating_sub(cur.pos);
        (remaining > xlen).then(|| (remaining - xlen) as usize)
    }

    /// Starts the crossfade when the current track enters its last `crossfade` seconds.
    fn maybe_start_fade(&mut self) -> bool {
        let xlen = self.crossfade_frames();
        if xlen == 0 || self.fading.is_some() {
            return false;
        }
        let (Some(cur), Some(next)) = (self.cur.as_ref(), self.next.as_mut()) else {
            return false;
        };
        next.pump(BLOCK);
        if !next.ready || next.failed.is_some() || next.available() == 0 {
            return false;
        }
        let Some(total) = cur.total else {
            return false;
        };
        let remaining = total.saturating_sub(cur.pos);
        if remaining > xlen {
            return false;
        }
        let mut len = remaining;
        if let Some(nt) = next.total {
            len = len.min(nt / 2);
        }
        if (len as f64) < MIN_FADE_SECS * self.rate as f64 {
            return false;
        }
        let incoming = self.next.take().expect("checked above");
        let outgoing = self.cur.replace(incoming).expect("checked above");
        self.fading = Some((outgoing, Fade { pos: 0, len }));
        self.queue.advance(true);
        self.emit_queue();
        true
    }

    /// Mixes up to `n` frames into `self.mix`. Returns how many were produced (fewer when a
    /// source is not ready: the device then plays silence until it is).
    fn render(&mut self, n: usize) -> usize {
        if self.mix.len() < n * 2 {
            self.mix.resize(n * 2, 0.0);
            self.side.resize(n * 2, 0.0);
        }
        let mut done = 0;
        for _ in 0..64 {
            if done >= n {
                break;
            }
            let Some(cur) = self.cur.as_mut() else {
                break;
            };
            cur.pump(n - done);
            if let Some(err) = cur.failed.take() {
                self.on_failure(err);
                break;
            }
            if cur.drained() {
                self.on_track_end();
                continue;
            }
            if self.maybe_start_fade() {
                continue;
            }
            let until_fade = self.frames_until_fade();
            let cur = self.cur.as_mut().expect("present");
            let mut k = (n - done).min(cur.available());
            if let Some((fo, fade)) = self.fading.as_mut() {
                fo.pump(k);
                let fo_avail = if fo.drained() || fo.failed.is_some() {
                    usize::MAX
                } else {
                    fo.available()
                };
                k = k.min(fo_avail).min((fade.len - fade.pos) as usize);
            } else if let Some(until) = until_fade {
                k = k.min(until);
            }
            if k == 0 {
                if self
                    .fading
                    .as_ref()
                    .is_some_and(|(fo, f)| f.pos >= f.len || fo.drained())
                {
                    self.fading = None;
                    continue;
                }
                break; // waiting for data
            }
            self.markers.push_back(Marker {
                at: self.written + done as u64,
                play_id: cur.play_id,
                uid: cur.uid,
                track: cur.track.clone(),
                pos: cur.pos,
                total: cur.total,
            });
            let out = &mut self.mix[done * 2..(done + k) * 2];
            cur.read(k, out);
            self.failures = 0;
            if let Some((fo, fade)) = self.fading.as_mut() {
                let side = &mut self.side[..k * 2];
                let have = k.min(fo.available());
                fo.read(have, side);
                side[have * 2..].fill(0.0);
                for (i, (o, s)) in out
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(side.as_chunks::<2>().0.iter())
                    .enumerate()
                {
                    let t = (fade.pos + i as u64) as f32 / fade.len as f32;
                    let (g_out, g_in) = equal_power(t);
                    o[0] = o[0] * g_in + s[0] * g_out;
                    o[1] = o[1] * g_in + s[1] * g_out;
                }
                fade.pos += k as u64;
                if fade.pos >= fade.len {
                    self.fading = None;
                }
            }
            done += k;
        }
        done
    }

    /// The current track ended: go on with the next one (gapless when pre-loaded).
    fn on_track_end(&mut self) {
        let finished = self.cur.take();
        self.fading = None;
        if let Some(next) = self.next.take() {
            self.queue.advance(true);
            self.cur = Some(next);
            self.emit_queue();
            return;
        }
        match self.queue.advance(true) {
            Some(_) => {
                self.emit_queue();
                self.resume_ms = 0;
                self.ensure_current();
            }
            None => self.queue_ran_out(finished.map(|f| f.play_id)),
        }
    }

    fn queue_ran_out(&mut self, last_play_id: Option<u64>) {
        self.draining = true;
        self.at_end = true;
        if last_play_id.is_none() || self.eoq_sent_for != last_play_id {
            self.eoq_sent_for = last_play_id;
            self.emit(PlayerEvent::EndOfQueue);
        }
    }

    /// The current track cannot be played: report it and skip to the next one.
    fn on_failure(&mut self, message: String) {
        let failed = self.cur.take();
        self.fading = None;
        self.next = None;
        self.failures += 1;
        let track = failed.as_ref().map(|f| (*f.track).clone());
        tracing::warn!("track failed: {message}");
        self.emit(PlayerEvent::Error { track, message });
        if self.failures >= self.queue.len().max(1) {
            // Every track failed in a row: stop instead of looping.
            self.failures = 0;
            self.stop();
            return;
        }
        match self.queue.advance(false) {
            Some(_) => {
                self.emit_queue();
                self.resume_ms = 0;
                self.ensure_current();
            }
            None => self.queue_ran_out(failed.map(|f| f.play_id)),
        }
    }

    // ----- what is heard --------------------------------------------------------------------

    /// The marker describing the audio heard now, with the position inside its track.
    fn audible_marker(&mut self) -> Option<(&Marker, u64)> {
        let consumed = self.shared.consumed();
        while self.markers.len() > 1 && self.markers[1].at <= consumed {
            self.markers.pop_front();
        }
        let m = self.markers.front()?;
        let pos = m.pos + consumed.saturating_sub(m.at);
        Some((m, pos))
    }

    fn position_ms(&mut self) -> u64 {
        let rate = self.rate.max(1) as u64;
        match self.audible_marker() {
            Some((_, pos)) => pos * 1000 / rate,
            None => match &self.cur {
                Some(c) => c.pos * 1000 / rate,
                None => self.resume_ms,
            },
        }
    }

    fn update_state(&mut self) {
        let state = match self.intent {
            Intent::Stopped => PlaybackState::Stopped,
            Intent::Paused => PlaybackState::Paused,
            Intent::Playing => {
                let queued = self.written.saturating_sub(self.shared.consumed());
                let starving = queued < (self.rate / 50) as u64;
                // No audio yet: the source is opening (or about to), or the decoder is behind.
                let waiting = self.producer.is_none()
                    || match &self.cur {
                        Some(c) => !c.ended && c.available() == 0,
                        None => self.queue.current().is_some() && !self.at_end,
                    };
                if starving && waiting && !self.draining {
                    PlaybackState::Buffering
                } else {
                    PlaybackState::Playing
                }
            }
        };
        if state != self.reported {
            self.reported = state;
            self.emit(PlayerEvent::StateChanged(state));
        }
    }

    fn update_audible(&mut self, force_position: bool) {
        // The queue ran out and the ring played out: stopped.
        if self.draining && self.shared.consumed() >= self.written {
            self.draining = false;
            self.set_intent(Intent::Stopped);
            self.markers.clear();
            self.resume_ms = 0;
        }
        self.update_state();

        let rate = self.rate.max(1) as u64;
        let heard = match self.audible_marker() {
            Some((m, pos)) => Some((m.uid, m.play_id, m.track.clone(), pos, m.total)),
            None => match &self.cur {
                Some(c) => Some((c.uid, c.play_id, c.track.clone(), c.pos, c.total)),
                None => self.queue.current().map(|e| {
                    let total =
                        (e.track.duration_secs > 0).then(|| e.track.duration_secs as u64 * rate);
                    (
                        e.uid,
                        0,
                        Arc::new(e.track.clone()),
                        self.resume_ms * rate / 1000,
                        total,
                    )
                }),
            },
        };
        let key = heard.as_ref().map(|h| (h.0, h.1));
        let mut changed = false;
        if key != self.audible {
            // Same entry between stopped and playing: not a new track for the UI.
            let same_entry_restarted = matches!(
                (self.audible, key),
                (Some((a, pa)), Some((b, pb))) if a == b && (pa == 0 || pb == 0)
            );
            self.audible = key;
            if !same_entry_restarted {
                changed = true;
                self.emit(PlayerEvent::TrackChanged {
                    track: heard.as_ref().map(|h| (*h.2).clone()),
                    index: heard.as_ref().and_then(|h| self.queue.index_of(h.0)),
                });
            }
        }
        let due =
            self.intent == Intent::Playing && self.last_position.elapsed() >= POSITION_INTERVAL;
        if force_position || changed || due {
            self.last_position = Instant::now();
            let (position_ms, duration_ms) = match &heard {
                Some(h) => (h.3 * 1000 / rate, h.4.map(|t| t * 1000 / rate)),
                None => (0, None),
            };
            self.emit(PlayerEvent::Position {
                position_ms,
                duration_ms,
            });
        }
    }
}

fn layer_gain(track: &Track, normalize: bool) -> f32 {
    if normalize {
        db_to_linear(normalization_gain_db(track.gain_db))
    } else {
        1.0
    }
}
