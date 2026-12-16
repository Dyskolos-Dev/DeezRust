//! Decoding with symphonia (MP3, FLAC; WAV/PCM too). Output is always interleaved stereo f32 at
//! the source's own sample rate: mono is duplicated, extra channels beyond the first two dropped.
use crate::error::{PlayerError, Result};
use crate::source::{MediaSource, SymphoniaSource};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

/// Consecutive undecodable packets after which a stream is declared broken.
const MAX_BAD_PACKETS: u32 = 64;

pub(crate) struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    sample_rate: u32,
    time_base: Option<TimeBase>,
    num_frames: Option<u64>,
    /// Frames still to drop from the decoder output (an accurate seek lands on a packet start).
    skip: u64,
    scratch: Vec<f32>,
}

impl Decoder {
    /// Probes the stream and prepares a decoder. `gapless` trims encoder delay and padding.
    pub(crate) fn open(source: MediaSource, gapless: bool) -> Result<Self> {
        let mut hint = Hint::new();
        if let Some(ext) = source.format_hint.as_deref() {
            hint.with_extension(ext);
        }
        let mss =
            MediaSourceStream::new(Box::new(SymphoniaSource::new(source)), Default::default());
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| PlayerError::Decode(format!("unsupported format: {e}")))?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| PlayerError::Decode("no audio track".into()))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| PlayerError::Decode("no audio codec parameters".into()))?;
        let sample_rate = params
            .sample_rate
            .filter(|r| *r > 0)
            .ok_or_else(|| PlayerError::Decode("unknown sample rate".into()))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default().gapless(gapless))
            .map_err(|e| PlayerError::Decode(format!("unsupported codec: {e}")))?;
        Ok(Self {
            track_id: track.id,
            time_base: track.time_base,
            num_frames: track.num_frames,
            sample_rate,
            format,
            decoder,
            skip: 0,
            scratch: Vec::new(),
        })
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Playable length in frames at the source rate, when the container says.
    pub(crate) fn num_frames(&self) -> Option<u64> {
        self.num_frames
    }

    /// Decodes the next packet and appends its frames (stereo interleaved) to `out`.
    /// Returns `Ok(false)` at the end of the stream.
    pub(crate) fn decode_next(&mut self, out: &mut Vec<f32>) -> Result<bool> {
        let mut bad = 0;
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) | Err(SymError::ResetRequired) => return Ok(false),
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Ok(false)
                }
                Err(SymError::DecodeError(_)) => {
                    bad += 1;
                    if bad > MAX_BAD_PACKETS {
                        return Err(PlayerError::Decode("too many corrupt packets".into()));
                    }
                    continue;
                }
                Err(e) => return Err(PlayerError::Decode(e.to_string())),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let buf = match self.decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => {
                    bad += 1;
                    if bad > MAX_BAD_PACKETS {
                        return Err(PlayerError::Decode("too many corrupt packets".into()));
                    }
                    continue;
                }
                Err(e) => return Err(PlayerError::Decode(e.to_string())),
            };
            let frames = buf.frames();
            if frames == 0 {
                continue;
            }
            let channels = buf.spec().channels().count().max(1);
            buf.copy_to_vec_interleaved(&mut self.scratch);
            let skip = (self.skip.min(frames as u64)) as usize;
            self.skip -= skip as u64;
            out.reserve((frames - skip) * 2);
            for frame in self.scratch.chunks_exact(channels).skip(skip) {
                let (l, r) = if channels == 1 {
                    (frame[0], frame[0])
                } else {
                    (frame[0], frame[1])
                };
                out.push(l);
                out.push(r);
            }
            if frames > skip {
                return Ok(true);
            }
        }
    }

    /// Seeks to `frame` (source rate). Returns the frame the next decoded sample belongs to.
    pub(crate) fn seek(&mut self, frame: u64) -> Result<u64> {
        let time = Time::try_from_secs_f64(frame as f64 / self.sample_rate as f64)
            .ok_or_else(|| PlayerError::Decode("seek position out of range".into()))?;
        let seeked = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|e| PlayerError::Decode(format!("seek failed: {e}")))?;
        self.decoder.reset();
        let delta = (seeked.required_ts.get() - seeked.actual_ts.get()).max(0) as u64;
        self.skip = self.ts_to_frames(delta);
        Ok(frame)
    }

    fn ts_to_frames(&self, ts: u64) -> u64 {
        match self.time_base {
            Some(tb) => {
                let (n, d) = (tb.numer.get() as u128, tb.denom.get() as u128);
                (ts as u128 * n * self.sample_rate as u128 / d) as u64
            }
            None => ts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{flac_bytes, sine, wav_bytes};
    use std::io::Cursor;

    fn decode_all(mut d: Decoder) -> Vec<f32> {
        let mut out = Vec::new();
        while d.decode_next(&mut out).unwrap() {}
        out
    }

    #[test]
    fn decodes_a_generated_wav() {
        let pcm = sine(440.0, 44_100, 22_050, 0.5);
        let src = MediaSource::new(Cursor::new(wav_bytes(&pcm, 44_100, 1))).with_hint("wav");
        let d = Decoder::open(src, true).unwrap();
        assert_eq!(d.sample_rate(), 44_100);
        assert_eq!(d.num_frames(), Some(22_050));
        let out = decode_all(d);
        assert_eq!(out.len(), 22_050 * 2, "mono is duplicated to stereo");
        for (i, frame) in out.as_chunks::<2>().0.iter().enumerate().step_by(97) {
            assert!((frame[0] - pcm[i]).abs() < 1e-3, "sample {i}");
            assert_eq!(frame[0], frame[1]);
        }
    }

    #[test]
    fn decodes_a_generated_flac() {
        let left = sine(1000.0, 48_000, 9_000, 0.4);
        let right = sine(250.0, 48_000, 9_000, 0.3);
        let mut interleaved = Vec::new();
        for (l, r) in left.iter().zip(&right) {
            interleaved.push(*l);
            interleaved.push(*r);
        }
        let src = MediaSource::new(Cursor::new(flac_bytes(&interleaved, 48_000, 2)));
        let d = Decoder::open(src, true).unwrap();
        assert_eq!(d.sample_rate(), 48_000);
        assert_eq!(d.num_frames(), Some(9_000));
        let out = decode_all(d);
        assert_eq!(out.len(), 9_000 * 2);
        for (got, want) in out.iter().zip(&interleaved).step_by(31) {
            assert!((got - want).abs() < 1e-3, "{got} vs {want}");
        }
    }

    #[test]
    fn seeks_accurately() {
        let pcm: Vec<f32> = (0..44_100).map(|i| (i as f32 / 44_100.0) - 0.5).collect();
        let src = MediaSource::new(Cursor::new(wav_bytes(&pcm, 44_100, 1)));
        let mut d = Decoder::open(src, true).unwrap();
        assert_eq!(d.seek(30_000).unwrap(), 30_000);
        let mut out = Vec::new();
        assert!(d.decode_next(&mut out).unwrap());
        assert!(
            (out[0] - pcm[30_000]).abs() < 1e-3,
            "{} vs {}",
            out[0],
            pcm[30_000]
        );
    }

    #[test]
    fn garbage_is_an_error() {
        let src = MediaSource::new(Cursor::new(vec![7u8; 4096]));
        assert!(matches!(
            Decoder::open(src, true),
            Err(PlayerError::Decode(_))
        ));
    }
}
