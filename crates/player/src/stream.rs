//! One decode thread per playing or pre-loaded track: opens the source (which may block on the
//! network), decodes, resamples to the output rate and hands chunks to the mixer over a bounded
//! channel. The mixer never blocks on it.
use crate::decode::Decoder;
use crate::error::PlayerError;
use crate::resample::StereoResampler;
use crate::source::SourceProvider;
use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, SendTimeoutError, Sender};
use dz_core::model::Track;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Frames per chunk sent to the mixer.
const CHUNK_FRAMES: usize = 2048;
/// Chunks buffered ahead (≈ 1.4 s at 48 kHz).
const CHANNEL_CHUNKS: usize = 32;

pub(crate) enum StreamMsg {
    /// The source is open. `total_frames`: playable length at the output rate, if known.
    Ready {
        total_frames: Option<u64>,
    },
    /// Stereo frames at the output rate; `start` is the track position of the first one.
    Chunk {
        start: u64,
        samples: Vec<f32>,
    },
    End,
    Failed(String),
}

enum StreamCmd {
    /// Restart at `ms`, producing frames at `out_rate`.
    Seek { epoch: u32, ms: u64, out_rate: u32 },
}

/// Handle to a track's decode thread. Dropping it stops the thread.
pub(crate) struct TrackStream {
    cmd: Sender<StreamCmd>,
    msgs: Receiver<(u32, StreamMsg)>,
    stop: Arc<AtomicBool>,
    epoch: u32,
}

impl TrackStream {
    pub(crate) fn spawn(
        provider: Arc<dyn SourceProvider>,
        track: Track,
        out_rate: u32,
        start_ms: u64,
        gapless: bool,
    ) -> Self {
        let (cmd_tx, cmd_rx) = unbounded();
        let (msg_tx, msg_rx) = bounded(CHANNEL_CHUNKS);
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            cmds: cmd_rx,
            msgs: msg_tx,
            stop: stop.clone(),
            epoch: 0,
        };
        let name = format!("dz-decode-{}", track.id);
        let spawned = std::thread::Builder::new().name(name).spawn(move || {
            worker.run(provider, track, out_rate, start_ms, gapless);
        });
        if let Err(e) = spawned {
            tracing::error!("cannot start a decode thread: {e}");
        }
        Self {
            cmd: cmd_tx,
            msgs: msg_rx,
            stop,
            epoch: 0,
        }
    }

    /// Restarts at `ms` (at `out_rate`, which may differ after a device change). Messages
    /// produced before this call are discarded.
    pub(crate) fn seek(&mut self, ms: u64, out_rate: u32) {
        self.epoch = self.epoch.wrapping_add(1);
        let _ = self.cmd.send(StreamCmd::Seek {
            epoch: self.epoch,
            ms,
            out_rate,
        });
    }

    /// The next message of the current epoch, without blocking.
    pub(crate) fn try_recv(&self) -> Option<StreamMsg> {
        loop {
            match self.msgs.try_recv() {
                Ok((epoch, msg)) if epoch == self.epoch => return Some(msg),
                Ok(_) => continue,
                Err(crossbeam_channel::TryRecvError::Empty) => return None,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    return Some(StreamMsg::Failed("the decoder stopped".into()))
                }
            }
        }
    }
}

impl Drop for TrackStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Worker {
    cmds: Receiver<StreamCmd>,
    msgs: Sender<(u32, StreamMsg)>,
    stop: Arc<AtomicBool>,
    epoch: u32,
}

/// Why the worker stopped sending.
enum Interrupt {
    Stop,
    Command,
}

impl Worker {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Sends without blocking forever: gives up when stopped or when a command arrives (the
    /// message would be stale).
    fn send(&self, msg: StreamMsg) -> Result<(), Interrupt> {
        let mut msg = (self.epoch, msg);
        loop {
            if self.stopped() {
                return Err(Interrupt::Stop);
            }
            if !self.cmds.is_empty() {
                return Err(Interrupt::Command);
            }
            match self.msgs.send_timeout(msg, Duration::from_millis(20)) {
                Ok(()) => return Ok(()),
                Err(SendTimeoutError::Timeout(m)) => msg = m,
                Err(SendTimeoutError::Disconnected(_)) => return Err(Interrupt::Stop),
            }
        }
    }

    fn run(
        mut self,
        provider: Arc<dyn SourceProvider>,
        track: Track,
        mut out_rate: u32,
        start_ms: u64,
        gapless: bool,
    ) {
        let opened = provider
            .open(&track)
            .map_err(|e| PlayerError::Source(e.to_string()))
            .and_then(|src| Decoder::open(src, gapless));
        let mut decoder = match opened {
            Ok(d) => d,
            Err(e) => {
                let _ = self.send(StreamMsg::Failed(e.to_string()));
                return;
            }
        };
        let mut pending_seek = Some((self.epoch, start_ms, out_rate));
        let mut resampler = None;
        let mut pos = 0u64;
        let mut ended = false;
        let mut decoded = Vec::with_capacity(8192);
        let mut out = Vec::with_capacity(CHUNK_FRAMES * 4);

        loop {
            if self.stopped() {
                return;
            }
            // Commands: only the latest seek matters.
            while let Ok(StreamCmd::Seek {
                epoch,
                ms,
                out_rate,
            }) = self.cmds.try_recv()
            {
                pending_seek = Some((epoch, ms, out_rate));
            }
            if let Some((epoch, ms, rate)) = pending_seek.take() {
                let rate_changed = rate != out_rate || resampler.is_none();
                self.epoch = epoch;
                out_rate = rate;
                out.clear();
                ended = false;
                let src_rate = decoder.sample_rate();
                let target = ms * src_rate as u64 / 1000;
                let at = if target == 0 && pos == 0 && resampler.is_none() {
                    0
                } else {
                    match decoder.seek(target) {
                        Ok(at) => at,
                        Err(e) => {
                            // Past the end, or not seekable: report the end of the track.
                            tracing::debug!("seek to {ms} ms failed: {e}");
                            ended = true;
                            target
                        }
                    }
                };
                pos = at * out_rate as u64 / src_rate as u64;
                if rate_changed {
                    match StereoResampler::new(src_rate, out_rate) {
                        Ok(r) => resampler = Some(r),
                        Err(e) => {
                            let _ = self.send(StreamMsg::Failed(e.to_string()));
                            return;
                        }
                    }
                } else if let Some(r) = &mut resampler {
                    r.reset();
                }
                let total_frames = decoder
                    .num_frames()
                    .map(|n| n * out_rate as u64 / src_rate as u64);
                if self.send(StreamMsg::Ready { total_frames }).is_err() {
                    continue;
                }
                if ended && self.send(StreamMsg::End).is_err() {
                    continue;
                }
            }
            let Some(rs) = resampler.as_mut() else {
                return;
            };

            if ended {
                // Wait for a seek (or to be dropped).
                match self.cmds.recv_timeout(Duration::from_millis(50)) {
                    Ok(StreamCmd::Seek {
                        epoch,
                        ms,
                        out_rate,
                    }) => pending_seek = Some((epoch, ms, out_rate)),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                continue;
            }

            decoded.clear();
            let more = match decoder.decode_next(&mut decoded) {
                Ok(more) => more,
                Err(e) => {
                    let _ = self.send(StreamMsg::Failed(e.to_string()));
                    // Keep the thread until a seek or drop: the mixer decides what to do.
                    ended = true;
                    continue;
                }
            };
            rs.process(&decoded, &mut out);
            if !more {
                rs.flush(&mut out);
            }
            while out.len() >= CHUNK_FRAMES * 2 || (!more && !out.is_empty()) {
                let n = (CHUNK_FRAMES * 2).min(out.len());
                let samples: Vec<f32> = out.drain(..n).collect();
                let start = pos;
                pos += (n / 2) as u64;
                if self.send(StreamMsg::Chunk { start, samples }).is_err() {
                    break;
                }
            }
            if !more {
                ended = true;
                let _ = self.send(StreamMsg::End);
            }
        }
    }
}
