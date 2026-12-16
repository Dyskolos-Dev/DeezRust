//! Audio output. The mixer writes finished stereo frames into a lock-free ring; the device
//! callback ([`Sink`]) reads them, applies the volume (smoothed) and pause fades, and counts the
//! frames played so the engine knows the audible position.
mod cpal_out;
mod null;

pub use cpal_out::{output_devices, OutputDevice};
pub use null::{NullCapture, NullOutput, NULL_DEVICE_NAME};

pub(crate) use cpal_out::CpalOutput;
pub(crate) use null::NullBackend;

use crate::error::Result;
use crossbeam_channel::Sender;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

/// State shared between the engine and the device callback.
#[derive(Debug)]
pub(crate) struct OutputShared {
    /// Target amplitude (volume curve and mute applied), f32 bits.
    volume: AtomicU32,
    paused: AtomicBool,
    /// Frames taken from the ring (played or discarded by a flush).
    consumed: AtomicU64,
    /// Discard everything written before this frame (seek, stop).
    flush_to: AtomicU64,
}

impl OutputShared {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            volume: AtomicU32::new(1f32.to_bits()),
            paused: AtomicBool::new(true),
            consumed: AtomicU64::new(0),
            flush_to: AtomicU64::new(0),
        })
    }

    pub(crate) fn set_volume(&self, amplitude: f32) {
        self.volume.store(amplitude.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub(crate) fn consumed(&self) -> u64 {
        self.consumed.load(Ordering::Acquire)
    }

    pub(crate) fn flush_to(&self, frame: u64) {
        self.flush_to.store(frame, Ordering::Release);
    }

    pub(crate) fn reset_counters(&self) {
        self.consumed.store(0, Ordering::Release);
        self.flush_to.store(0, Ordering::Release);
    }
}

/// The real-time side: reads the ring. Lock-free and allocation-free.
pub struct Sink {
    ring: rtrb::Consumer<f32>,
    shared: Arc<OutputShared>,
    consumed: u64,
    gain: f32,
    /// Per-frame smoothing coefficient (≈ 5 ms).
    coef: f32,
}

impl Sink {
    pub(crate) fn new(ring: rtrb::Consumer<f32>, shared: Arc<OutputShared>, rate: u32) -> Self {
        let consumed = shared.consumed();
        Self {
            ring,
            shared,
            consumed,
            gain: 0.0,
            coef: 1.0 - (-1.0 / (0.005 * rate.max(1) as f32)).exp(),
        }
    }

    fn apply_flush(&mut self) {
        let flush_to = self.shared.flush_to.load(Ordering::Acquire);
        while self.consumed < flush_to {
            let frames = ((flush_to - self.consumed) as usize).min(self.ring.slots() / 2);
            if frames == 0 {
                break;
            }
            if let Ok(chunk) = self.ring.read_chunk(frames * 2) {
                chunk.commit_all();
            }
            self.consumed += frames as u64;
        }
    }

    /// Fills `out` (interleaved stereo). Missing frames (underrun, pause) are silence.
    pub fn render(&mut self, out: &mut [f32]) {
        let got = self.render_available(out);
        out[got * 2..].fill(0.0);
    }

    /// Writes at most `out.len() / 2` frames, only those already in the ring; returns the
    /// count. While paused (once faded out) nothing is consumed.
    pub fn render_available(&mut self, out: &mut [f32]) -> usize {
        self.apply_flush();
        let paused = self.shared.paused.load(Ordering::Relaxed);
        let target = if paused {
            0.0
        } else {
            f32::from_bits(self.shared.volume.load(Ordering::Relaxed))
        };
        if paused && self.gain < 1e-4 {
            self.gain = 0.0;
            return 0;
        }
        let want = out.len() / 2;
        let frames = want.min(self.ring.slots() / 2);
        if frames == 0 {
            return 0;
        }
        let Ok(chunk) = self.ring.read_chunk(frames * 2) else {
            return 0;
        };
        let (a, b) = chunk.as_slices();
        // Whole frames only are written and the capacity is even: the wrap never splits a frame.
        debug_assert!(a.len() % 2 == 0);
        for (pair, o) in a
            .as_chunks::<2>()
            .0
            .iter()
            .chain(b.as_chunks::<2>().0.iter())
            .zip(out.as_chunks_mut::<2>().0.iter_mut())
        {
            self.gain += (target - self.gain) * self.coef;
            o[0] = pair[0] * self.gain;
            o[1] = pair[1] * self.gain;
        }
        chunk.commit_all();
        self.consumed += frames as u64;
        self.shared.consumed.store(self.consumed, Ordering::Release);
        frames
    }
}

/// What the device reports to the engine.
#[derive(Debug, Clone)]
pub(crate) enum OutputEvent {
    /// The device went away or the default device changed: reopen.
    Lost(String),
    /// Any other stream error.
    Error(String),
}

/// The device actually opened.
#[derive(Debug, Clone)]
pub(crate) struct OutputParams {
    pub sample_rate: u32,
    pub device_name: String,
}

/// An output backend, owned by the engine thread.
pub(crate) trait Backend {
    /// Chooses the device (None: the system default) and its format.
    fn prepare(&mut self, device: Option<&str>) -> Result<OutputParams>;
    /// Starts playing from `sink` on the prepared device.
    fn start(&mut self, sink: Sink, events: Sender<OutputEvent>) -> Result<()>;
    /// Stops and releases the device.
    fn close(&mut self);
    /// Whether a device with this name exists now.
    fn device_exists(&self, name: &str) -> bool;
}

/// Which output a [`crate::Player`] uses.
#[derive(Debug, Clone, Default)]
pub enum OutputKind {
    /// The system audio API through cpal (WASAPI on Windows).
    #[default]
    Device,
    /// No device: consumes audio on a timer. For tests and headless use.
    Null(NullOutput),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink_with(frames: &[f32], cap: usize) -> (Sink, rtrb::Producer<f32>, Arc<OutputShared>) {
        let (mut p, c) = rtrb::RingBuffer::new(cap);
        for s in frames {
            p.push(*s).unwrap();
        }
        let shared = OutputShared::new();
        shared.set_paused(false);
        (Sink::new(c, shared.clone(), 48_000), p, shared)
    }

    #[test]
    fn volume_ramps_without_clicks_and_counts_frames() {
        let input = vec![0.5f32; 2 * 4800];
        let (mut sink, _p, shared) = sink_with(&input, 2 * 8192);
        shared.set_volume(1.0);
        let mut out = vec![0.0; 2 * 4800];
        sink.render(&mut out);
        assert!(out[0] < 0.05, "starts from silence: {}", out[0]);
        assert!((out[out.len() - 1] - 0.5).abs() < 1e-3);
        assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.01));
        assert_eq!(shared.consumed(), 4800);
    }

    #[test]
    fn flush_discards_and_pause_stops_consuming() {
        let input: Vec<f32> = (0..2000).map(|i| i as f32).collect();
        let (mut sink, _p, shared) = sink_with(&input, 4096);
        shared.flush_to(600);
        let mut out = vec![0.0; 2];
        assert_eq!(sink.render_available(&mut out), 1);
        assert_eq!(shared.consumed(), 601);

        let (mut sink, _p, shared) = sink_with(&vec![0.5; 2 * 20_000], 2 * 20_000);
        shared.set_volume(1.0);
        let mut out = vec![0.0; 2 * 4800];
        sink.render(&mut out);
        shared.set_paused(true);
        let mut faded = 0;
        let mut out = vec![0.0; 2 * 256];
        loop {
            let n = sink.render_available(&mut out);
            if n == 0 {
                break;
            }
            faded += n;
            assert!(faded < 4800, "the pause fade-out is short");
        }
        assert!(faded > 100, "but not a click: {faded}");
        assert!(out[..2].iter().all(|s| s.abs() < 0.01));
        assert_eq!(
            sink.render_available(&mut out),
            0,
            "then nothing is consumed"
        );
        assert_eq!(shared.consumed(), 4800 + faded as u64);
    }

    #[test]
    fn wrapped_ring_reads_in_order() {
        let (mut p, c) = rtrb::RingBuffer::new(10);
        let shared = OutputShared::new();
        shared.set_paused(false);
        let mut sink = Sink::new(c, shared.clone(), 48_000);
        sink.gain = 1.0;
        for s in 0..8 {
            p.push(s as f32).unwrap();
        }
        let mut out = vec![0.0; 6];
        assert_eq!(sink.render_available(&mut out), 3);
        for s in 8..14 {
            p.push(s as f32).unwrap();
        }
        let mut out = vec![0.0; 10];
        assert_eq!(sink.render_available(&mut out), 4);
        assert_eq!(out[..8], [6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0]);
    }
}
