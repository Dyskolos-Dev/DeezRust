//! Peak limiter at the end of the chain: stops normalisation boosts and EQ from clipping.
//! Instant attack (the output never exceeds the ceiling), exponential release.

/// Ceiling: -0.3 dBFS.
pub const LIMITER_CEILING: f32 = 0.966;
const RELEASE_SECS: f32 = 0.15;

#[derive(Debug, Clone)]
pub struct Limiter {
    ceiling: f32,
    gain: f32,
    release: f32,
}

impl Limiter {
    pub fn new(sample_rate: u32) -> Self {
        let mut l = Self {
            ceiling: LIMITER_CEILING,
            gain: 1.0,
            release: 0.0,
        };
        l.set_sample_rate(sample_rate);
        l
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.release = (-1.0 / (RELEASE_SECS * sample_rate.max(1) as f32)).exp();
    }

    /// Current gain reduction (1 = none).
    pub fn gain(&self) -> f32 {
        self.gain
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    /// Limits interleaved stereo in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.as_chunks_mut::<2>().0.iter_mut() {
            let peak = frame[0].abs().max(frame[1].abs());
            let target = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            };
            self.gain = if target < self.gain {
                target
            } else {
                // Release towards `target` from below: never above it.
                target + (self.gain - target) * self.release
            };
            frame[0] *= self.gain;
            frame[1] *= self.gain;
            // NaN/inf from a broken stream must not reach the device.
            for s in frame.iter_mut() {
                if !s.is_finite() {
                    *s = 0.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::sine;

    #[test]
    fn never_exceeds_the_ceiling() {
        let mut l = Limiter::new(48_000);
        let mono = sine(100.0, 48_000, 48_000, 2.5);
        let mut buf: Vec<f32> = mono.iter().flat_map(|s| [*s, -*s * 0.5]).collect();
        l.process(&mut buf);
        let peak = buf.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak <= LIMITER_CEILING + 1e-6, "peak {peak}");
        assert!(
            peak > LIMITER_CEILING * 0.95,
            "loud input stays loud: {peak}"
        );
    }

    #[test]
    fn quiet_signal_passes_untouched() {
        let mut l = Limiter::new(44_100);
        let mono = sine(440.0, 44_100, 4410, 0.5);
        let mut buf: Vec<f32> = mono.iter().flat_map(|s| [*s, *s]).collect();
        let before = buf.clone();
        l.process(&mut buf);
        assert_eq!(buf, before);
        assert_eq!(l.gain(), 1.0);
    }

    #[test]
    fn releases_after_a_peak() {
        let mut l = Limiter::new(48_000);
        let mut spike = vec![1.9f32, 1.9];
        l.process(&mut spike);
        assert!((spike[0] - LIMITER_CEILING).abs() < 1e-6);
        let mut quiet = vec![0.1f32; 2 * 48_000];
        l.process(&mut quiet);
        assert!(l.gain() > 0.99, "gain {}", l.gain());
    }

    #[test]
    fn non_finite_samples_are_silenced() {
        let mut l = Limiter::new(48_000);
        let mut buf = vec![f32::NAN, 0.2, f32::INFINITY, 0.1];
        l.process(&mut buf);
        assert!(buf
            .iter()
            .all(|s| s.is_finite() && s.abs() <= LIMITER_CEILING));
    }
}
