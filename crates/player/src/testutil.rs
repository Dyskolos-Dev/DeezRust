//! Test fixtures generated in memory: sine waves, 16-bit WAV and FLAC (verbatim subframes) files.

pub(crate) fn sine(freq: f32, rate: u32, frames: usize, amp: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| amp * (std::f32::consts::TAU * freq * i as f32 / rate as f32).sin())
        .collect()
}

fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// A 16-bit PCM WAV file from interleaved samples.
pub(crate) fn wav_bytes(samples: &[f32], rate: u32, channels: u16) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + data_len as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&channels.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    v.extend_from_slice(&(channels * 2).to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&to_i16(*s).to_le_bytes());
    }
    v
}

#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    bits: u32,
}

impl BitWriter {
    fn put(&mut self, value: u64, bits: u32) {
        for i in (0..bits).rev() {
            self.acc = (self.acc << 1) | ((value >> i) & 1);
            self.bits += 1;
            if self.bits == 8 {
                self.bytes.push(self.acc as u8);
                self.acc = 0;
                self.bits = 0;
            }
        }
    }
}

fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for b in data {
        crc ^= (*b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// A 16-bit FLAC file from interleaved samples, with verbatim (uncompressed) subframes.
pub(crate) fn flac_bytes(samples: &[f32], rate: u32, channels: u16) -> Vec<u8> {
    const BLOCK: usize = 4096;
    let ch = channels as usize;
    let frames = samples.len() / ch;
    let mut out = b"fLaC".to_vec();

    let mut info = BitWriter::default();
    info.put(1, 1); // last metadata block
    info.put(0, 7); // STREAMINFO
    info.put(34, 24);
    info.put(BLOCK as u64, 16);
    info.put(BLOCK as u64, 16);
    info.put(0, 24);
    info.put(0, 24);
    info.put(rate as u64, 20);
    info.put(ch as u64 - 1, 3);
    info.put(15, 5);
    info.put(frames as u64, 36);
    info.put(0, 64);
    info.put(0, 64);
    out.extend_from_slice(&info.bytes);

    for (n, start) in (0..frames).step_by(BLOCK).enumerate() {
        let len = BLOCK.min(frames - start);
        let mut f = BitWriter::default();
        f.put(0b11_1111_1111_1110, 14);
        f.put(0, 1);
        f.put(0, 1); // fixed block size
        f.put(0b0111, 4); // block size - 1 follows, 16 bits
        f.put(0b0000, 4); // sample rate from STREAMINFO
        f.put(ch as u64 - 1, 4); // independent channels
        f.put(0b100, 3); // 16 bits per sample
        f.put(0, 1);
        assert!(n < 128, "fixture too long for a one-byte frame number");
        f.put(n as u64, 8);
        f.put(len as u64 - 1, 16);
        let crc = crc8(&f.bytes);
        f.put(crc as u64, 8);
        for c in 0..ch {
            f.put(0b0000_0010, 8); // verbatim subframe, no wasted bits
            for i in start..start + len {
                f.put(to_i16(samples[i * ch + c]) as u16 as u64, 16);
            }
        }
        let crc = crc16(&f.bytes);
        f.put(crc as u64, 16);
        out.extend_from_slice(&f.bytes);
    }
    out
}
