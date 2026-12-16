//! 10-band graphic equaliser: RBJ peaking biquads at `Equalizer::FREQUENCIES_HZ`, plus preamp.
use dz_core::settings::Equalizer;

/// One-octave bands: Q = √2.
const BAND_Q: f64 = std::f64::consts::SQRT_2;
/// Band and preamp gains are clamped to this range, in dB.
pub const MAX_GAIN_DB: f32 = 12.0;

/// A biquad filter (transposed direct form II, f64 state) for interleaved stereo.
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl Biquad {
    pub fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    /// RBJ "Audio EQ Cookbook" peaking filter.
    pub fn peaking(freq_hz: f64, q: f64, gain_db: f64, sample_rate: f64) -> Self {
        let mut f = Self::identity();
        f.set_peaking(freq_hz, q, gain_db, sample_rate);
        f
    }

    /// Changes the coefficients, keeping the filter state (no click on live changes).
    pub fn set_peaking(&mut self, freq_hz: f64, q: f64, gain_db: f64, sample_rate: f64) {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = std::f64::consts::TAU * freq_hz / sample_rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = (-2.0 * cos) / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = (-2.0 * cos) / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    pub fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }

    #[inline]
    fn tick(&mut self, ch: usize, x: f64) -> f64 {
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }

    /// Filters interleaved stereo in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.as_chunks_mut::<2>().0.iter_mut() {
            frame[0] = self.tick(0, frame[0] as f64) as f32;
            frame[1] = self.tick(1, frame[1] as f64) as f32;
        }
    }

    /// The filter's gain at `freq_hz`, in dB, from its coefficients.
    pub fn magnitude_db(&self, freq_hz: f64, sample_rate: f64) -> f64 {
        let w = std::f64::consts::TAU * freq_hz / sample_rate;
        // H(z) at z = e^{jw}: numerator and denominator as complex numbers.
        let (c1, s1) = (w.cos(), -w.sin());
        let (c2, s2) = ((2.0 * w).cos(), -(2.0 * w).sin());
        let num = (
            self.b0 + self.b1 * c1 + self.b2 * c2,
            self.b1 * s1 + self.b2 * s2,
        );
        let den = (
            1.0 + self.a1 * c1 + self.a2 * c2,
            self.a1 * s1 + self.a2 * s2,
        );
        let mag2 = (num.0 * num.0 + num.1 * num.1) / (den.0 * den.0 + den.1 * den.1);
        10.0 * mag2.log10()
    }
}

/// A named EQ preset: band gains at `Equalizer::FREQUENCIES_HZ` and a preamp, in dB.
/// Presets that boost carry a negative preamp to keep headroom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqPreset {
    pub name: &'static str,
    pub bands_db: [f32; 10],
    pub preamp_db: f32,
}

impl EqPreset {
    /// Finds a preset by name, ignoring case.
    pub fn by_name(name: &str) -> Option<&'static EqPreset> {
        EQ_PRESETS
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// The `Equalizer` settings for this preset.
    pub fn to_settings(&self, enabled: bool) -> Equalizer {
        Equalizer {
            enabled,
            preset: self.name.to_string(),
            bands_db: self.bands_db,
            preamp_db: self.preamp_db,
        }
    }
}

/// The built-in presets, in display order.
pub const EQ_PRESETS: [EqPreset; 10] = [
    EqPreset {
        name: "Flat",
        bands_db: [0.0; 10],
        preamp_db: 0.0,
    },
    EqPreset {
        name: "Bass boost",
        bands_db: [6.0, 5.0, 4.0, 2.5, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        preamp_db: -4.0,
    },
    EqPreset {
        name: "Treble boost",
        bands_db: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 5.0, 6.0],
        preamp_db: -4.0,
    },
    EqPreset {
        name: "Vocal",
        bands_db: [-2.0, -2.0, -1.0, 1.0, 3.0, 4.0, 3.0, 1.5, 0.0, -1.0],
        preamp_db: -2.5,
    },
    EqPreset {
        name: "Rock",
        bands_db: [5.0, 4.0, 3.0, 1.0, -1.0, -1.0, 1.0, 3.0, 4.0, 5.0],
        preamp_db: -3.5,
    },
    EqPreset {
        name: "Pop",
        bands_db: [-1.0, 1.0, 3.0, 4.0, 3.0, 1.0, -0.5, -1.0, -1.0, -1.0],
        preamp_db: -2.5,
    },
    EqPreset {
        name: "Electronic",
        bands_db: [5.0, 4.0, 1.5, 0.0, -2.0, 1.5, 0.5, 1.5, 4.0, 5.0],
        preamp_db: -3.5,
    },
    EqPreset {
        name: "Classical",
        bands_db: [3.0, 2.5, 2.0, 1.0, -1.0, -1.0, 0.0, 1.5, 2.5, 3.0],
        preamp_db: -2.0,
    },
    EqPreset {
        name: "Jazz",
        bands_db: [3.0, 2.0, 1.0, 2.0, -1.5, -1.5, 0.0, 1.0, 2.0, 3.0],
        preamp_db: -2.0,
    },
    EqPreset {
        name: "Loudness",
        bands_db: [6.0, 5.0, 2.5, 0.0, -1.0, 0.0, 0.0, 1.0, 4.0, 5.0],
        preamp_db: -4.0,
    },
];

/// The live equaliser: configured from `dz_core::settings::Equalizer`, adjustable while playing.
#[derive(Debug, Clone)]
pub struct Equalizer10 {
    sample_rate: f64,
    enabled: bool,
    preamp: f32,
    gains_db: [f32; 10],
    preamp_db: f32,
    bands: [Biquad; 10],
    /// Bands at 0 dB (or above Nyquist) are skipped.
    active: [bool; 10],
}

impl Equalizer10 {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate as f64,
            enabled: false,
            preamp: 1.0,
            gains_db: [0.0; 10],
            preamp_db: 0.0,
            bands: [Biquad::identity(); 10],
            active: [false; 10],
        }
    }

    pub fn configure(&mut self, settings: &Equalizer) {
        self.enabled = settings.enabled;
        for (dst, src) in self.gains_db.iter_mut().zip(settings.bands_db) {
            *dst = if src.is_finite() {
                src.clamp(-MAX_GAIN_DB, MAX_GAIN_DB)
            } else {
                0.0
            };
        }
        self.preamp_db = if settings.preamp_db.is_finite() {
            settings.preamp_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB)
        } else {
            0.0
        };
        self.update();
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        if self.sample_rate != sample_rate as f64 {
            self.sample_rate = sample_rate as f64;
            for b in &mut self.bands {
                b.reset();
            }
            self.update();
        }
    }

    fn update(&mut self) {
        self.preamp = super::db_to_linear(self.preamp_db);
        for (i, freq) in Equalizer::FREQUENCIES_HZ.iter().enumerate() {
            let freq = *freq as f64;
            let gain = self.gains_db[i] as f64;
            let usable = freq < self.sample_rate * 0.45;
            let was_active = self.active[i];
            self.active[i] = usable && gain.abs() > 1e-3;
            if self.active[i] {
                if !was_active {
                    self.bands[i].reset();
                }
                self.bands[i].set_peaking(freq, BAND_Q, gain, self.sample_rate);
            }
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Filters interleaved stereo in place (no-op when disabled).
    pub fn process(&mut self, buf: &mut [f32]) {
        if !self.enabled {
            return;
        }
        if self.preamp != 1.0 {
            for s in buf.iter_mut() {
                *s *= self.preamp;
            }
        }
        for (band, active) in self.bands.iter_mut().zip(self.active) {
            if active {
                band.process(buf);
            }
        }
    }

    /// The EQ's total gain at `freq_hz` in dB (bands + preamp), e.g. to draw its curve.
    pub fn response_db(&self, freq_hz: f32) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let bands: f64 = self
            .bands
            .iter()
            .zip(self.active)
            .filter(|(_, a)| *a)
            .map(|(b, _)| b.magnitude_db(freq_hz as f64, self.sample_rate))
            .sum();
        bands as f32 + self.preamp_db
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::db_to_linear;
    use crate::testutil::sine;

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn settings(bands_db: [f32; 10], preamp_db: f32) -> Equalizer {
        Equalizer {
            enabled: true,
            preset: "Custom".into(),
            bands_db,
            preamp_db,
        }
    }

    #[test]
    fn peaking_filter_has_its_gain_at_the_centre() {
        for gain in [-12.0, -6.0, 3.0, 6.0, 12.0] {
            let f = Biquad::peaking(1000.0, BAND_Q, gain, 48_000.0);
            assert!((f.magnitude_db(1000.0, 48_000.0) - gain).abs() < 1e-6);
            // Far from the band: almost untouched.
            assert!(f.magnitude_db(20.0, 48_000.0).abs() < 0.1);
        }
    }

    #[test]
    fn eq_boosts_a_sine_at_the_band_centre() {
        for (band, freq) in Equalizer::FREQUENCIES_HZ.iter().enumerate() {
            let mut bands = [0.0; 10];
            bands[band] = 6.0;
            let mut eq = Equalizer10::new(48_000);
            eq.configure(&settings(bands, 0.0));
            let mono = sine(*freq, 48_000, 48_000, 0.25);
            let mut buf: Vec<f32> = mono.iter().flat_map(|s| [*s, *s]).collect();
            eq.process(&mut buf);
            // Steady state: skip the first half second.
            let left: Vec<f32> = buf
                .as_chunks::<2>()
                .0
                .iter()
                .skip(24_000)
                .map(|f| f[0])
                .collect();
            let gain_db = 20.0 * (rms(&left) / rms(&mono[24_000..])).log10();
            assert!((gain_db - 6.0).abs() < 0.3, "{freq} Hz: {gain_db} dB");
            assert!((eq.response_db(*freq) - 6.0).abs() < 0.05);
        }
    }

    #[test]
    fn preamp_and_disabled_eq() {
        let mut eq = Equalizer10::new(44_100);
        eq.configure(&settings([0.0; 10], -6.0));
        let mut buf = vec![0.5f32; 64];
        eq.process(&mut buf);
        assert!((buf[10] - 0.5 * db_to_linear(-6.0)).abs() < 1e-6);

        let mut off = settings([12.0; 10], 12.0);
        off.enabled = false;
        eq.configure(&off);
        let mut buf = vec![0.5f32; 64];
        eq.process(&mut buf);
        assert!(buf.iter().all(|s| *s == 0.5));
    }

    #[test]
    fn presets_are_complete_and_in_range() {
        let names: Vec<&str> = EQ_PRESETS.iter().map(|p| p.name).collect();
        assert_eq!(
            names,
            [
                "Flat",
                "Bass boost",
                "Treble boost",
                "Vocal",
                "Rock",
                "Pop",
                "Electronic",
                "Classical",
                "Jazz",
                "Loudness"
            ]
        );
        for p in &EQ_PRESETS {
            assert!(p.bands_db.iter().all(|g| g.abs() <= MAX_GAIN_DB));
        }
        assert_eq!(EqPreset::by_name("bass BOOST").unwrap().name, "Bass boost");
        assert!(EqPreset::by_name("nope").is_none());
        let s = EqPreset::by_name("Rock").unwrap().to_settings(true);
        assert_eq!(s.preset, "Rock");
        assert!(s.enabled);
    }
}
