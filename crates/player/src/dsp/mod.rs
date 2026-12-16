//! The DSP chain, all on interleaved stereo f32 at the output rate:
//! per-track normalisation gain → crossfade mix → 10-band EQ (+ preamp) → limiter → volume.
mod eq;
mod limiter;

pub use eq::{Biquad, EqPreset, Equalizer10, EQ_PRESETS};
pub use limiter::Limiter;

/// Loudness the normalisation aims for, in LUFS.
pub const TARGET_LOUDNESS_LUFS: f32 = -14.0;
/// Most a quiet track is boosted by normalisation; the limiter catches the peaks.
pub const MAX_NORMALIZATION_BOOST_DB: f32 = 6.0;
/// Most a loud track is cut by normalisation.
pub const MAX_NORMALIZATION_CUT_DB: f32 = 18.0;

pub fn db_to_linear(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn linear_to_db(gain: f32) -> f32 {
    20.0 * gain.max(1e-9).log10()
}

/// The gain normalisation applies to a track, in dB, from Deezer's `gain_db` (the track's
/// measured loudness, ≈ LUFS). Unknown loudness: no change.
pub fn normalization_gain_db(track_gain_db: Option<f32>) -> f32 {
    match track_gain_db {
        Some(g) if g.is_finite() => {
            (TARGET_LOUDNESS_LUFS - g).clamp(-MAX_NORMALIZATION_CUT_DB, MAX_NORMALIZATION_BOOST_DB)
        }
        _ => 0.0,
    }
}

/// Volume slider (0..=1) to amplitude, on a perceptual (cubic) curve: 0.5 ≈ -18 dB.
pub fn perceptual_volume(volume: f32) -> f32 {
    let v = if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.0
    };
    v * v * v
}

/// Equal-power crossfade gains at progress `t` (0 = start, 1 = end): `(outgoing, incoming)`.
/// `out² + in² = 1` all along, so the perceived loudness stays constant.
pub fn equal_power(t: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    (t.cos(), t.sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossfade_keeps_power_constant() {
        for i in 0..=100 {
            let (a, b) = equal_power(i as f32 / 100.0);
            assert!((a * a + b * b - 1.0).abs() < 1e-5, "t={i}");
        }
        assert_eq!(equal_power(0.0), (1.0, 0.0));
        let (a, b) = equal_power(1.0);
        assert!(a.abs() < 1e-6 && (b - 1.0).abs() < 1e-6);
        let (a, b) = equal_power(0.5);
        assert!((a - b).abs() < 1e-6, "equal gains (-3 dB) in the middle");
    }

    #[test]
    fn normalization_targets_minus_14() {
        assert_eq!(normalization_gain_db(Some(-9.0)), -5.0);
        assert_eq!(normalization_gain_db(Some(-16.0)), 2.0);
        assert_eq!(
            normalization_gain_db(Some(-40.0)),
            MAX_NORMALIZATION_BOOST_DB
        );
        assert_eq!(normalization_gain_db(None), 0.0);
        assert_eq!(normalization_gain_db(Some(f32::NAN)), 0.0);
    }

    #[test]
    fn volume_curve_is_perceptual() {
        assert_eq!(perceptual_volume(0.0), 0.0);
        assert_eq!(perceptual_volume(1.0), 1.0);
        assert_eq!(perceptual_volume(2.0), 1.0);
        let half = linear_to_db(perceptual_volume(0.5));
        assert!((half + 18.06).abs() < 0.1, "{half}");
        let mut last = 0.0;
        for i in 1..=100 {
            let g = perceptual_volume(i as f32 / 100.0);
            assert!(g > last);
            last = g;
        }
    }
}
