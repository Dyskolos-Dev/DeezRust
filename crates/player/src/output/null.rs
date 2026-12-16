//! An output without a device: a thread consumes the audio on a clock (optionally faster than
//! real time) and can keep what it played. Used by tests and for headless runs.
use super::{Backend, OutputEvent, OutputParams, Sink};
use crate::error::Result;
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const NULL_DEVICE_NAME: &str = "Null output";

/// Settings of the null output.
#[derive(Debug, Clone)]
pub struct NullOutput {
    pub sample_rate: u32,
    /// Playback speed: 1.0 = real time, 10.0 = ten times faster.
    pub speed: f32,
    /// Keeps every frame played (interleaved stereo), when set.
    pub capture: Option<NullCapture>,
}

impl Default for NullOutput {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            speed: 1.0,
            capture: None,
        }
    }
}

/// The audio a [`NullOutput`] played.
#[derive(Debug, Clone, Default)]
pub struct NullCapture(Arc<Mutex<Vec<f32>>>);

impl NullCapture {
    pub fn new() -> Self {
        Self::default()
    }

    /// Interleaved stereo samples played so far.
    pub fn samples(&self) -> Vec<f32> {
        self.0.lock().clone()
    }

    pub fn frames(&self) -> usize {
        self.0.lock().len() / 2
    }

    pub fn clear(&self) {
        self.0.lock().clear();
    }
}

pub(crate) struct NullBackend {
    cfg: NullOutput,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl NullBackend {
    pub(crate) fn new(cfg: NullOutput) -> Self {
        Self {
            cfg,
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
        }
    }
}

impl Backend for NullBackend {
    fn prepare(&mut self, _device: Option<&str>) -> Result<OutputParams> {
        self.close();
        Ok(OutputParams {
            sample_rate: self.cfg.sample_rate,
            device_name: NULL_DEVICE_NAME.into(),
        })
    }

    fn start(&mut self, mut sink: Sink, _events: Sender<OutputEvent>) -> Result<()> {
        self.stop = Arc::new(AtomicBool::new(false));
        let stop = self.stop.clone();
        let rate = self.cfg.sample_rate as f64 * self.cfg.speed.max(0.01) as f64;
        let capture = self.cfg.capture.clone();
        let thread = std::thread::Builder::new()
            .name("dz-null-output".into())
            .spawn(move || {
                let mut buf = vec![0f32; 2 * 8192];
                let mut last = Instant::now();
                let mut budget = 0f64;
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(2));
                    let now = Instant::now();
                    budget =
                        (budget + now.duration_since(last).as_secs_f64() * rate).min(rate * 0.05);
                    last = now;
                    while budget >= 1.0 {
                        let want = (budget as usize).min(buf.len() / 2);
                        let got = sink.render_available(&mut buf[..want * 2]);
                        if got == 0 {
                            break;
                        }
                        budget -= got as f64;
                        if let Some(c) = &capture {
                            c.0.lock().extend_from_slice(&buf[..got * 2]);
                        }
                    }
                }
            })?;
        self.thread = Some(thread);
        Ok(())
    }

    fn close(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn device_exists(&self, name: &str) -> bool {
        name == NULL_DEVICE_NAME
    }
}

impl Drop for NullBackend {
    fn drop(&mut self) {
        self.close();
    }
}
