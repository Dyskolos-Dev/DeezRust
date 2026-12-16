//! Stereo sample-rate conversion to the device rate (rubato's synchronous FFT resampler).
//! The resampler's delay is trimmed at the start and its tail flushed at the end, so a resampled
//! track keeps its exact length (gapless playback stays gapless).
use crate::error::{PlayerError, Result};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};

const CHUNK: usize = 1024;

pub(crate) struct StereoResampler {
    inner: Option<Inner>,
}

struct Inner {
    fft: Fft<f32>,
    in_rate: u64,
    out_rate: u64,
    pending: Vec<f32>,
    out_buf: Vec<f32>,
    skip: usize,
    in_total: u64,
    out_total: u64,
}

impl StereoResampler {
    pub(crate) fn new(in_rate: u32, out_rate: u32) -> Result<Self> {
        if in_rate == out_rate {
            return Ok(Self { inner: None });
        }
        let fft = Fft::<f32>::new(
            in_rate as usize,
            out_rate as usize,
            CHUNK,
            2,
            FixedSync::Input,
        )
        .map_err(|e| PlayerError::Decode(format!("resampler: {e}")))?;
        let skip = fft.output_delay();
        let out_buf = vec![0.0; fft.output_frames_max() * 2];
        Ok(Self {
            inner: Some(Inner {
                fft,
                in_rate: in_rate as u64,
                out_rate: out_rate as u64,
                pending: Vec::with_capacity(CHUNK * 4),
                out_buf,
                skip,
                in_total: 0,
                out_total: 0,
            }),
        })
    }

    /// Converts stereo interleaved `input`, appending what is ready to `out`.
    pub(crate) fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        match &mut self.inner {
            None => out.extend_from_slice(input),
            Some(inner) => {
                inner.in_total += (input.len() / 2) as u64;
                inner.pending.extend_from_slice(input);
                while inner.pending.len() / 2 >= inner.fft.input_frames_next() {
                    inner.run(None, out);
                }
            }
        }
    }

    /// End of input: emits the remaining frames, so the output length matches the input's.
    pub(crate) fn flush(&mut self, out: &mut Vec<f32>) {
        let Some(inner) = &mut self.inner else {
            return;
        };
        let expected = (inner.in_total * inner.out_rate).div_ceil(inner.in_rate);
        let mut guard = 0;
        while inner.out_total < expected && guard < 64 {
            let partial = (inner.pending.len() / 2).min(inner.fft.input_frames_next());
            inner.run(Some(partial), out);
            guard += 1;
        }
        if inner.out_total > expected {
            let extra = (inner.out_total - expected) as usize;
            out.truncate(out.len().saturating_sub(extra * 2));
            inner.out_total = expected;
        }
    }

    /// Forgets buffered input (after a seek).
    pub(crate) fn reset(&mut self) {
        if let Some(inner) = &mut self.inner {
            inner.fft.reset();
            inner.pending.clear();
            inner.skip = inner.fft.output_delay();
            inner.in_total = 0;
            inner.out_total = 0;
        }
    }
}

impl Inner {
    /// Runs one chunk. `partial`: only that many of the pending frames are real input (≤ the
    /// pending count); the rest of the chunk is silence.
    fn run(&mut self, partial: Option<usize>, out: &mut Vec<f32>) {
        let need = self.fft.input_frames_next();
        let avail = self.pending.len() / 2;
        let valid = partial.unwrap_or(need).min(avail);
        // The resampler reads `need` frames whatever `partial_len` says: pad with silence.
        if avail < need {
            self.pending.resize(need * 2, 0.0);
        }
        let mut indexing = Indexing::new();
        if partial.is_some() {
            indexing = indexing.partial_len(valid);
        }
        let cap = self.out_buf.len() / 2;
        let result = {
            let input = InterleavedSlice::new(&self.pending[..], 2, need)
                .expect("input buffer sized for the resampler");
            let mut output = InterleavedSlice::new_mut(&mut self.out_buf[..], 2, cap)
                .expect("output buffer sized for the resampler");
            self.fft
                .process_into_buffer(&input, &mut output, Some(&indexing))
        };
        match result {
            Ok((_, produced)) => {
                let skip = self.skip.min(produced);
                self.skip -= skip;
                out.extend_from_slice(&self.out_buf[skip * 2..produced * 2]);
                self.out_total += (produced - skip) as u64;
            }
            Err(e) => tracing::warn!("resampler error: {e}"),
        }
        self.pending.drain(..valid * 2);
        // Drop the padding, keep the real frames not consumed yet.
        self.pending.truncate((avail - valid) * 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::sine;

    fn stereo(mono: &[f32]) -> Vec<f32> {
        mono.iter().flat_map(|s| [*s, *s]).collect()
    }

    #[test]
    fn keeps_exact_length_and_pitch() {
        let input = stereo(&sine(1000.0, 44_100, 44_100, 0.5));
        let mut r = StereoResampler::new(44_100, 48_000).unwrap();
        let mut out = Vec::new();
        for chunk in input.chunks(2 * 777) {
            r.process(chunk, &mut out);
        }
        r.flush(&mut out);
        assert_eq!(out.len() / 2, 48_000);
        // Count zero crossings of the left channel in the middle: 1 kHz → ≈ 2 per ms.
        let left: Vec<f32> = out.as_chunks::<2>().0.iter().map(|f| f[0]).collect();
        let mid = &left[4_800..43_200];
        let crossings = mid
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        let expected = 2.0 * 1000.0 * mid.len() as f32 / 48_000.0;
        assert!(
            (crossings as f32 - expected).abs() < 4.0,
            "{crossings} vs {expected}"
        );
        let peak = mid.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.02, "peak {peak}");
    }

    #[test]
    fn same_rate_is_a_passthrough() {
        let input = stereo(&sine(440.0, 48_000, 1000, 0.5));
        let mut r = StereoResampler::new(48_000, 48_000).unwrap();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        r.flush(&mut out);
        assert_eq!(out, input);
    }
}
