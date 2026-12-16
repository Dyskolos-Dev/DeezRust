//! The encrypted file format.
//!
//! ```text
//! header (32 bytes, authenticated as AAD of every chunk)
//!   "DZOF" | version u8 | 3 reserved | chunk size u32 LE | nonce prefix [8] | track id u64 LE | 4 reserved
//! chunk 0 | chunk 1 | ... | last chunk       (each = AES-256-GCM ciphertext + 16 byte tag)
//! ```
//!
//! Every chunk holds `chunk size` plaintext bytes except the last one (1..=chunk size, or 0 for an
//! empty file). The nonce of chunk `i` is `nonce prefix | i (u32 BE)`, and the AAD is the header plus
//! a flag marking the final chunk: reordering chunks, dropping the tail or editing the header all
//! fail authentication. Plain length and chunk count come from the file size, so random access
//! (`Seek`) only decrypts the chunk it lands in.
use std::io::{self, Read, Seek, SeekFrom, Write};

use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::{Aead, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use dz_core::Id;

use crate::error::Error;

pub const CHUNK_SIZE: u32 = 64 * 1024;
const MAGIC: &[u8; 4] = b"DZOF";
const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 32;
const TAG_LEN: u64 = 16;
const MIN_CHUNK: u32 = 1024;
const MAX_CHUNK: u32 = 16 * 1024 * 1024;

fn nonce(prefix: &[u8; 8], index: u32) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..8].copy_from_slice(prefix);
    n[8..].copy_from_slice(&index.to_be_bytes());
    n
}

fn aad(header: &[u8; HEADER_LEN], last: bool) -> [u8; HEADER_LEN + 1] {
    let mut a = [0u8; HEADER_LEN + 1];
    a[..HEADER_LEN].copy_from_slice(header);
    a[HEADER_LEN] = u8::from(last);
    a
}

fn encode_header(chunk_size: u32, prefix: &[u8; 8], track_id: Id) -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    h[..4].copy_from_slice(MAGIC);
    h[4] = VERSION;
    h[8..12].copy_from_slice(&chunk_size.to_le_bytes());
    h[12..20].copy_from_slice(prefix);
    h[20..28].copy_from_slice(&track_id.to_le_bytes());
    h
}

fn invalid_data(e: Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e)
}

/// Encrypts what is written to it into `inner`. Call [`finish`](Self::finish) to seal the file:
/// a file that was not finished is detected as truncated when read.
pub struct EncryptWriter<W: Write> {
    inner: W,
    cipher: Aes256Gcm,
    header: [u8; HEADER_LEN],
    prefix: [u8; 8],
    chunk_size: usize,
    buf: Vec<u8>,
    index: u32,
    plain_len: u64,
    file_len: u64,
}

impl<W: Write> EncryptWriter<W> {
    pub fn new(inner: W, cipher: Aes256Gcm, track_id: Id) -> io::Result<Self> {
        Self::with_chunk_size(inner, cipher, track_id, CHUNK_SIZE)
    }

    pub fn with_chunk_size(
        mut inner: W,
        cipher: Aes256Gcm,
        track_id: Id,
        chunk_size: u32,
    ) -> io::Result<Self> {
        assert!(
            (MIN_CHUNK..=MAX_CHUNK).contains(&chunk_size),
            "chunk size out of range"
        );
        let mut prefix = [0u8; 8];
        OsRng.fill_bytes(&mut prefix);
        let header = encode_header(chunk_size, &prefix, track_id);
        inner.write_all(&header)?;
        Ok(Self {
            inner,
            cipher,
            header,
            prefix,
            chunk_size: chunk_size as usize,
            buf: Vec::with_capacity(chunk_size as usize),
            index: 0,
            plain_len: 0,
            file_len: HEADER_LEN as u64,
        })
    }

    fn flush_chunk(&mut self, last: bool) -> io::Result<()> {
        let n = nonce(&self.prefix, self.index);
        let a = aad(&self.header, last);
        let ct = self
            .cipher
            .encrypt(
                Nonce::from_slice(&n),
                Payload {
                    msg: &self.buf,
                    aad: &a,
                },
            )
            .map_err(|_| io::Error::other("chunk encryption failed"))?;
        self.inner.write_all(&ct)?;
        self.file_len += ct.len() as u64;
        self.plain_len += self.buf.len() as u64;
        self.buf.clear();
        self.index = self
            .index
            .checked_add(1)
            .ok_or_else(|| io::Error::other("file too large"))?;
        Ok(())
    }

    /// Seals the file. Returns the inner writer, the plaintext length and the file length.
    pub fn finish(mut self) -> io::Result<(W, u64, u64)> {
        // The last chunk is held back until here so it can carry the "final" flag.
        self.flush_chunk(true)?;
        self.inner.flush()?;
        Ok((self.inner, self.plain_len, self.file_len))
    }
}

impl<W: Write> Write for EncryptWriter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut rest = data;
        while !rest.is_empty() {
            if self.buf.len() == self.chunk_size {
                self.flush_chunk(false)?;
            }
            let take = (self.chunk_size - self.buf.len()).min(rest.len());
            self.buf.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Decrypts an encrypted file on the fly: `Read + Seek` over the plaintext.
///
/// Authentication failures surface as `io::ErrorKind::InvalidData` from `read`, so a player reading
/// a tampered file gets a clean error instead of garbage audio.
pub struct EncryptedReader<R: Read + Seek> {
    inner: R,
    cipher: Aes256Gcm,
    header: [u8; HEADER_LEN],
    prefix: [u8; 8],
    chunk_size: u64,
    chunks: u64,
    last_len: u64,
    plain_len: u64,
    pos: u64,
    cached: Option<(u64, Vec<u8>)>,
    scratch: Vec<u8>,
}

impl<R: Read + Seek> EncryptedReader<R> {
    /// Validates the header and the file size. `track_id` must match the one sealed in the file.
    pub fn new(mut inner: R, cipher: Aes256Gcm, track_id: Id) -> Result<Self, Error> {
        let file_len = inner.seek(SeekFrom::End(0))?;
        if file_len < HEADER_LEN as u64 + TAG_LEN {
            return Err(Error::corrupt("file is too short"));
        }
        inner.seek(SeekFrom::Start(0))?;
        let mut header = [0u8; HEADER_LEN];
        inner.read_exact(&mut header)?;
        if &header[..4] != MAGIC {
            return Err(Error::corrupt("not a DeezRust offline file"));
        }
        if header[4] != VERSION {
            return Err(Error::corrupt(format!(
                "unsupported format version {}",
                header[4]
            )));
        }
        let chunk_size = u32::from_le_bytes(header[8..12].try_into().expect("4 bytes"));
        if !(MIN_CHUNK..=MAX_CHUNK).contains(&chunk_size) {
            return Err(Error::corrupt("invalid chunk size"));
        }
        let mut prefix = [0u8; 8];
        prefix.copy_from_slice(&header[12..20]);
        let sealed_id = u64::from_le_bytes(header[20..28].try_into().expect("8 bytes"));
        if sealed_id != track_id {
            return Err(Error::corrupt(format!(
                "file belongs to track {sealed_id}, not {track_id}"
            )));
        }
        let chunk_size = u64::from(chunk_size);
        let stride = chunk_size + TAG_LEN;
        let body = file_len - HEADER_LEN as u64;
        let chunks = body.div_ceil(stride);
        let last_len = body - (chunks - 1) * stride;
        if last_len < TAG_LEN {
            return Err(Error::corrupt("file is truncated"));
        }
        if chunks > u64::from(u32::MAX) {
            return Err(Error::corrupt("file is too large"));
        }
        Ok(Self {
            inner,
            cipher,
            header,
            prefix,
            chunk_size,
            chunks,
            last_len,
            plain_len: body - chunks * TAG_LEN,
            pos: 0,
            cached: None,
            scratch: Vec::new(),
        })
    }

    /// Length of the plaintext (the audio file) in bytes.
    pub fn len(&self) -> u64 {
        self.plain_len
    }

    pub fn is_empty(&self) -> bool {
        self.plain_len == 0
    }

    fn load_chunk(&mut self, index: u64) -> io::Result<()> {
        if matches!(&self.cached, Some((i, _)) if *i == index) {
            return Ok(());
        }
        let last = index + 1 == self.chunks;
        let ct_len = if last {
            self.last_len
        } else {
            self.chunk_size + TAG_LEN
        };
        self.inner.seek(SeekFrom::Start(
            HEADER_LEN as u64 + index * (self.chunk_size + TAG_LEN),
        ))?;
        self.scratch.resize(ct_len as usize, 0);
        self.inner.read_exact(&mut self.scratch)?;
        let n = nonce(&self.prefix, index as u32);
        let a = aad(&self.header, last);
        let plain = self
            .cipher
            .decrypt(
                Nonce::from_slice(&n),
                Payload {
                    msg: &self.scratch,
                    aad: &a,
                },
            )
            .map_err(|_| {
                invalid_data(Error::corrupt(format!(
                    "chunk {index} failed authentication"
                )))
            })?;
        self.cached = Some((index, plain));
        Ok(())
    }

    /// Decrypts and authenticates every chunk.
    pub fn verify(&mut self) -> Result<(), Error> {
        for index in 0..self.chunks {
            self.load_chunk(index).map_err(|e| match e.kind() {
                io::ErrorKind::InvalidData => Error::corrupt(e.to_string()),
                _ => Error::Io(e),
            })?;
        }
        Ok(())
    }
}

impl<R: Read + Seek> Read for EncryptedReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos >= self.plain_len {
            return Ok(0);
        }
        let index = self.pos / self.chunk_size;
        self.load_chunk(index)?;
        let (_, plain) = self.cached.as_ref().expect("chunk just loaded");
        let off = (self.pos % self.chunk_size) as usize;
        let n = out.len().min(plain.len().saturating_sub(off));
        if n == 0 {
            return Err(invalid_data(Error::corrupt("chunk shorter than expected")));
        }
        out[..n].copy_from_slice(&plain[off..off + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for EncryptedReader<R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let target = match from {
            SeekFrom::Start(p) => i128::from(p),
            SeekFrom::End(d) => i128::from(self.plain_len) + i128::from(d),
            SeekFrom::Current(d) => i128::from(self.pos) + i128::from(d),
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before the start of the file",
            ));
        }
        self.pos = u64::try_from(target)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "seek too far"))?;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use aes_gcm::KeyInit;

    use super::*;

    fn cipher(byte: u8) -> Aes256Gcm {
        Aes256Gcm::new_from_slice(&[byte; 32]).unwrap()
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    fn seal(data: &[u8], chunk: u32) -> Vec<u8> {
        let mut w = EncryptWriter::with_chunk_size(Vec::new(), cipher(1), 42, chunk).unwrap();
        // Uneven writes to exercise the chunk buffer.
        for piece in data.chunks(777) {
            w.write_all(piece).unwrap();
        }
        let (out, plain, file) = w.finish().unwrap();
        assert_eq!(plain, data.len() as u64);
        assert_eq!(file, out.len() as u64);
        out
    }

    fn reader(bytes: Vec<u8>) -> Result<EncryptedReader<Cursor<Vec<u8>>>, Error> {
        EncryptedReader::new(Cursor::new(bytes), cipher(1), 42)
    }

    #[test]
    fn round_trip_all_sizes() {
        for len in [0, 1, 1023, 1024, 1025, 2048, 5000, 64 * 1024 * 2 + 5] {
            let data = sample(len);
            let mut r = reader(seal(&data, 1024)).unwrap();
            assert_eq!(r.len(), len as u64);
            let mut back = Vec::new();
            r.read_to_end(&mut back).unwrap();
            assert_eq!(back, data, "len {len}");
            r.verify().unwrap();
        }
    }

    #[test]
    fn ciphertext_hides_plaintext() {
        let data = vec![0x41u8; 4096];
        let sealed = seal(&data, 1024);
        assert!(!sealed.windows(16).any(|w| w == [0x41u8; 16]));
    }

    #[test]
    fn seek_reads_the_right_bytes() {
        let data = sample(10_000);
        let mut r = reader(seal(&data, 1024)).unwrap();
        r.seek(SeekFrom::Start(5000)).unwrap();
        let mut b = [0u8; 100];
        r.read_exact(&mut b).unwrap();
        assert_eq!(&b[..], &data[5000..5100]);
        // Across a chunk boundary, backwards, and from the end.
        r.seek(SeekFrom::Start(1000)).unwrap();
        r.read_exact(&mut b).unwrap();
        assert_eq!(&b[..], &data[1000..1100]);
        r.seek(SeekFrom::End(-50)).unwrap();
        let mut tail = Vec::new();
        r.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, &data[9950..]);
        r.seek(SeekFrom::Current(-10)).unwrap();
        assert_eq!(r.stream_position().unwrap(), 9990);
        assert!(r.seek(SeekFrom::Current(-20_000)).is_err());
        r.seek(SeekFrom::Start(20_000)).unwrap();
        assert_eq!(r.read(&mut b).unwrap(), 0);
    }

    #[test]
    fn flipped_byte_fails_cleanly() {
        let data = sample(5000);
        let mut sealed = seal(&data, 1024);
        let at = HEADER_LEN + 1024 + 16 + 10; // inside chunk 1
        sealed[at] ^= 1;
        let mut r = reader(sealed).unwrap();
        let mut b = vec![0u8; 1024];
        r.read_exact(&mut b).unwrap(); // chunk 0 is intact
        let err = r.read(&mut b).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(matches!(r.verify(), Err(Error::Corrupt(_))));
    }

    #[test]
    fn header_edit_fails() {
        let mut sealed = seal(&sample(3000), 1024);
        sealed[12] ^= 1; // nonce prefix
        let mut r = reader(sealed).unwrap();
        assert!(matches!(r.verify(), Err(Error::Corrupt(_))));
        let mut sealed = seal(&sample(3000), 1024);
        sealed[0] = b'X';
        assert!(matches!(reader(sealed), Err(Error::Corrupt(_))));
    }

    #[test]
    fn truncation_and_reordering_are_detected() {
        let data = sample(5000);
        let stride = 1024 + 16;
        let sealed = seal(&data, 1024);
        // Dropped tail at a chunk boundary: the new last chunk was not sealed as final.
        let cut = sealed[..HEADER_LEN + 2 * stride].to_vec();
        assert!(matches!(
            reader(cut).and_then(|mut r| r.verify()),
            Err(Error::Corrupt(_))
        ));
        // Cut inside a tag.
        let cut = sealed[..sealed.len() - 3].to_vec();
        assert!(matches!(
            reader(cut).and_then(|mut r| r.verify()),
            Err(Error::Corrupt(_))
        ));
        // Swapped chunks.
        let mut swapped = sealed.clone();
        let (a, b) = (HEADER_LEN, HEADER_LEN + stride);
        let first = swapped[a..a + stride].to_vec();
        let second = swapped[b..b + stride].to_vec();
        swapped[a..a + stride].copy_from_slice(&second);
        swapped[b..b + stride].copy_from_slice(&first);
        assert!(matches!(
            reader(swapped).and_then(|mut r| r.verify()),
            Err(Error::Corrupt(_))
        ));
        // Just a header.
        assert!(matches!(
            reader(sealed[..HEADER_LEN].to_vec()),
            Err(Error::Corrupt(_))
        ));
    }

    #[test]
    fn wrong_key_or_track_fails() {
        let sealed = seal(&sample(3000), 1024);
        let mut r = EncryptedReader::new(Cursor::new(sealed.clone()), cipher(2), 42).unwrap();
        assert!(matches!(r.verify(), Err(Error::Corrupt(_))));
        assert!(matches!(
            EncryptedReader::new(Cursor::new(sealed), cipher(1), 43),
            Err(Error::Corrupt(_))
        ));
    }
}
