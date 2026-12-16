//! Deezer's stream cipher ("BF_CBC_STRIPE").
//!
//! A track file is cut into 2048-byte chunks. Every third chunk (index 0, 3, 6…) that is a full
//! 2048 bytes is encrypted with Blowfish in CBC mode, IV `00 01 02 03 04 05 06 07`, restarted for
//! each chunk, without padding. The other chunks, and a last partial chunk, are plain. The key is
//! per track: with `h` the lowercase hex MD5 of the decimal track id, byte `i` of the 16-byte key
//! is `h[i] ^ h[i + 16] ^ SECRET[i]`.
//!
//! dz-offline can keep the encrypted bytes on disk (as Deezer serves them) and decrypt on read:
//! [`TrackKey::for_track`] gives the key, [`StripeCipher::decrypt_chunk`] a chunk, and
//! [`DecryptingReader`] wraps a seekable encrypted file.

use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};

use blowfish::cipher::{Block, BlockCipherDecrypt, KeyInit};
use blowfish::Blowfish;
use md5::{Digest, Md5};

/// Size of a cipher chunk, in bytes.
pub const CHUNK_SIZE: usize = 2048;

const SECRET: &[u8; 16] = b"g4el58wc0zvf9na1";
const IV: [u8; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

/// True when the chunk with this index (offset / [`CHUNK_SIZE`]) is encrypted, provided it is a
/// full chunk.
pub fn is_encrypted_chunk(index: u64) -> bool {
    index.is_multiple_of(3)
}

/// The Blowfish key of one track.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TrackKey([u8; 16]);

impl TrackKey {
    /// Derive the key of the track with this Deezer id.
    pub fn for_track(track_id: u64) -> Self {
        let hex = hex_lower(&Md5::digest(track_id.to_string().as_bytes()));
        let hex = hex.as_bytes();
        let mut key = [0u8; 16];
        for (i, k) in key.iter_mut().enumerate() {
            *k = hex[i] ^ hex[i + 16] ^ SECRET[i];
        }
        TrackKey(key)
    }

    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        TrackKey(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Debug for TrackKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TrackKey(..)")
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 0xf) as usize] as char);
    }
    s
}

/// A track's cipher, with the (costly) Blowfish key schedule done once.
#[derive(Clone)]
pub struct StripeCipher {
    bf: Blowfish,
}

impl fmt::Debug for StripeCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StripeCipher(..)")
    }
}

impl StripeCipher {
    pub fn new(key: &TrackKey) -> Self {
        let bf: Blowfish =
            Blowfish::new_from_slice(key.as_bytes()).expect("a 16-byte key is valid for Blowfish");
        StripeCipher { bf }
    }

    pub fn for_track(track_id: u64) -> Self {
        Self::new(&TrackKey::for_track(track_id))
    }

    /// Blowfish-CBC-decrypt one full chunk in place, whatever its index. A slice that is not
    /// exactly [`CHUNK_SIZE`] bytes long is left untouched (Deezer leaves partial chunks plain).
    pub fn decrypt_chunk(&self, chunk: &mut [u8]) {
        if chunk.len() != CHUNK_SIZE {
            return;
        }
        let mut prev = IV;
        let (blocks, _) = chunk.as_chunks_mut::<8>();
        for block in blocks {
            let cipher_block = *block;
            let mut b = Block::<Blowfish>::from(cipher_block);
            self.bf.decrypt_block(&mut b);
            for ((out, plain), iv) in block.iter_mut().zip(b.as_slice()).zip(prev) {
                *out = plain ^ iv;
            }
            prev = cipher_block;
        }
    }

    /// Decrypt `buf` in place, `buf` holding the file's bytes from `offset`, which must be a
    /// multiple of [`CHUNK_SIZE`]. Every full chunk whose index is a multiple of 3 is decrypted;
    /// a trailing partial chunk is left as is, which is right only when it ends the file.
    pub fn decrypt_stripe(&self, offset: u64, buf: &mut [u8]) {
        debug_assert!(
            offset.is_multiple_of(CHUNK_SIZE as u64),
            "offset must be chunk-aligned"
        );
        let first = offset / CHUNK_SIZE as u64;
        for (i, chunk) in buf.chunks_mut(CHUNK_SIZE).enumerate() {
            if is_encrypted_chunk(first + i as u64) {
                self.decrypt_chunk(chunk);
            }
        }
    }
}

/// Decrypt one 2048-byte chunk in place with this key (builds the key schedule each call: use a
/// [`StripeCipher`] for more than a few chunks). The caller decides whether the chunk is an
/// encrypted one, see [`is_encrypted_chunk`].
pub fn decrypt_chunk(key: &TrackKey, chunk: &mut [u8]) {
    StripeCipher::new(key).decrypt_chunk(chunk);
}

/// Decrypts a stream fed in arbitrary pieces, chunk by chunk.
#[derive(Debug)]
pub struct StripeDecryptor {
    cipher: Option<StripeCipher>,
    index: u64,
    pending: Vec<u8>,
}

impl StripeDecryptor {
    /// `start` is the file offset of the first byte that will be pushed; it must be chunk-aligned
    /// when there is a cipher. With `cipher: None` the bytes pass through (plain streams, e.g.
    /// podcast episodes), from any offset.
    pub fn new(cipher: Option<StripeCipher>, start: u64) -> Self {
        debug_assert!(
            cipher.is_none() || start.is_multiple_of(CHUNK_SIZE as u64),
            "start must be chunk-aligned"
        );
        StripeDecryptor {
            cipher,
            index: start / CHUNK_SIZE as u64,
            pending: Vec::with_capacity(CHUNK_SIZE),
        }
    }

    /// Feed bytes; complete, decrypted chunks are appended to `out`.
    pub fn push(&mut self, mut data: &[u8], out: &mut Vec<u8>) {
        if self.cipher.is_none() {
            out.extend_from_slice(data);
            return;
        }
        while !data.is_empty() {
            let take = (CHUNK_SIZE - self.pending.len()).min(data.len());
            self.pending.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.pending.len() == CHUNK_SIZE {
                if let (Some(c), true) = (&self.cipher, is_encrypted_chunk(self.index)) {
                    c.decrypt_chunk(&mut self.pending);
                }
                out.extend_from_slice(&self.pending);
                self.pending.clear();
                self.index += 1;
            }
        }
    }

    /// The end of the file was reached: the remaining partial chunk is plain.
    pub fn finish(&mut self, out: &mut Vec<u8>) {
        out.append(&mut self.pending);
    }
}

/// Reads an encrypted track file (as Deezer serves it) and yields decrypted bytes, with seeking.
#[derive(Debug)]
pub struct DecryptingReader<R> {
    inner: R,
    cipher: StripeCipher,
    len: u64,
    pos: u64,
    chunk_index: Option<u64>,
    chunk: Vec<u8>,
}

impl<R: Read + Seek> DecryptingReader<R> {
    pub fn new(mut inner: R, key: &TrackKey) -> io::Result<Self> {
        let len = inner.seek(SeekFrom::End(0))?;
        Ok(DecryptingReader {
            inner,
            cipher: StripeCipher::new(key),
            len,
            pos: 0,
            chunk_index: None,
            chunk: Vec::with_capacity(CHUNK_SIZE),
        })
    }

    /// Length of the file in bytes (the same encrypted or decrypted).
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn into_inner(self) -> R {
        self.inner
    }

    fn load_chunk(&mut self, index: u64) -> io::Result<()> {
        let start = index * CHUNK_SIZE as u64;
        self.inner.seek(SeekFrom::Start(start))?;
        let want = (self.len - start).min(CHUNK_SIZE as u64) as usize;
        self.chunk.resize(want, 0);
        self.inner.read_exact(&mut self.chunk)?;
        if is_encrypted_chunk(index) {
            self.cipher.decrypt_chunk(&mut self.chunk);
        }
        self.chunk_index = Some(index);
        Ok(())
    }
}

impl<R: Read + Seek> Read for DecryptingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let index = self.pos / CHUNK_SIZE as u64;
        if self.chunk_index != Some(index) {
            self.load_chunk(index)?;
        }
        let at = (self.pos % CHUNK_SIZE as u64) as usize;
        let n = (self.chunk.len() - at).min(buf.len());
        buf[..n].copy_from_slice(&self.chunk[at..at + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for DecryptingReader<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = resolve_seek(to, self.pos, Some(self.len))?;
        Ok(self.pos)
    }
}

/// The absolute position a seek lands on (`len` is needed for `SeekFrom::End`).
pub(crate) fn resolve_seek(to: SeekFrom, pos: u64, len: Option<u64>) -> io::Result<u64> {
    let target = match to {
        SeekFrom::Start(n) => Some(n),
        SeekFrom::Current(d) => pos.checked_add_signed(d),
        SeekFrom::End(d) => {
            let len = len.ok_or_else(|| {
                io::Error::new(io::ErrorKind::Unsupported, "stream length is unknown")
            })?;
            len.checked_add_signed(d)
        }
    };
    target.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "seek before the start of the stream",
        )
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use blowfish::cipher::BlockCipherEncrypt;
    use std::io::Cursor;

    /// Encrypt like Deezer does (test helper: the inverse of [`StripeCipher::decrypt_stripe`]).
    pub(crate) fn encrypt_stripe(key: &TrackKey, data: &mut [u8]) {
        let bf: Blowfish = Blowfish::new_from_slice(key.as_bytes()).unwrap();
        for (i, chunk) in data.chunks_mut(CHUNK_SIZE).enumerate() {
            if chunk.len() != CHUNK_SIZE || !is_encrypted_chunk(i as u64) {
                continue;
            }
            let mut prev = IV;
            let (blocks, _) = chunk.as_chunks_mut::<8>();
            for block in blocks {
                let mut b = [0u8; 8];
                for (j, x) in b.iter_mut().enumerate() {
                    *x = block[j] ^ prev[j];
                }
                let mut blk = Block::<Blowfish>::from(b);
                bf.encrypt_block(&mut blk);
                block.copy_from_slice(blk.as_slice());
                prev = *block;
            }
        }
    }

    /// The plaintext the stripe fixture was made from.
    pub(crate) fn fixture_plain() -> Vec<u8> {
        (0..2048 * 4 + 1000)
            .map(|i| ((i * 7 + 3) % 251) as u8)
            .collect()
    }

    /// Made with Python's hashlib (key derivation) and `openssl enc -bf-cbc` (encryption), so it
    /// checks this implementation against independent ones.
    pub(crate) const FIXTURE_ENC: &[u8] = include_bytes!("../tests/fixtures/stripe_3135556.enc");

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn blowfish_known_vectors() {
        // Eric Young's Blowfish vectors (also checked with openssl).
        let bf: Blowfish = Blowfish::new_from_slice(&[0u8; 8]).unwrap();
        let mut b = Block::<Blowfish>::from([0u8; 8]);
        bf.encrypt_block(&mut b);
        assert_eq!(b.as_slice(), unhex("4ef997456198dd78"));

        let bf: Blowfish =
            Blowfish::new_from_slice(&unhex("f0e1d2c3b4a5968778695a4b3c2d1e0f")).unwrap();
        let mut b = Block::<Blowfish>::try_from(&unhex("fedcba9876543210")[..]).unwrap();
        bf.encrypt_block(&mut b);
        assert_eq!(b.as_slice(), unhex("93142887ee3be15c"));
    }

    #[test]
    fn cbc_known_vector() {
        // Eric Young's CBC vector: key 0123456789ABCDEFF0E1D2C3B4A59687, IV FEDCBA9876543210.
        let key = unhex("0123456789abcdeff0e1d2c3b4a59687");
        let bf: Blowfish = Blowfish::new_from_slice(&key).unwrap();
        let mut data = unhex("6b77b4d63006dee605b156e27403979358deb9e7154616d959f1652bd5ff92cc");
        let mut prev: [u8; 8] = unhex("fedcba9876543210").try_into().unwrap();
        let (blocks, _) = data.as_chunks_mut::<8>();
        for block in blocks {
            let c = *block;
            let mut b = Block::<Blowfish>::from(c);
            bf.decrypt_block(&mut b);
            for j in 0..8 {
                block[j] = b[j] ^ prev[j];
            }
            prev = c;
        }
        assert_eq!(&data[..28], b"7654321 Now is the time for ");
    }

    #[test]
    fn key_derivation_matches_reference() {
        // md5("3135556") = 29a15fc70fb278009ab6988ce9a422e8, derived with Python.
        let key = TrackKey::for_track(3_135_556);
        assert_eq!(
            key.as_bytes(),
            &unhex("6c6c666b39662c37652575603c643439")[..]
        );
        assert_eq!(key.as_bytes(), b"llfk9f,7e%u`<d49");
        assert_ne!(TrackKey::for_track(3_135_557), key);
        assert_eq!(format!("{key:?}"), "TrackKey(..)");
    }

    #[test]
    fn decrypts_openssl_fixture() {
        let mut data = FIXTURE_ENC.to_vec();
        let plain = fixture_plain();
        assert_ne!(data, plain, "fixture chunks 0 and 3 are encrypted");
        assert_eq!(data[2048..4096], plain[2048..4096], "chunk 1 is plain");
        StripeCipher::for_track(3_135_556).decrypt_stripe(0, &mut data);
        assert_eq!(data, plain);
    }

    #[test]
    fn free_decrypt_chunk_matches() {
        let key = TrackKey::for_track(3_135_556);
        let mut chunk = FIXTURE_ENC[..CHUNK_SIZE].to_vec();
        decrypt_chunk(&key, &mut chunk);
        assert_eq!(chunk, fixture_plain()[..CHUNK_SIZE]);
        // A partial chunk is never touched.
        let mut short = FIXTURE_ENC[..100].to_vec();
        decrypt_chunk(&key, &mut short);
        assert_eq!(short, FIXTURE_ENC[..100]);
    }

    #[test]
    fn encrypt_helper_matches_openssl() {
        let mut data = fixture_plain();
        encrypt_stripe(&TrackKey::for_track(3_135_556), &mut data);
        assert_eq!(data, FIXTURE_ENC);
    }

    #[test]
    fn streaming_decryptor_any_split() {
        let plain = fixture_plain();
        for piece in [1, 7, 100, 2048, 3000, 10_000] {
            let mut d = StripeDecryptor::new(Some(StripeCipher::for_track(3_135_556)), 0);
            let mut out = Vec::new();
            for p in FIXTURE_ENC.chunks(piece) {
                d.push(p, &mut out);
                assert_eq!(out.len() % CHUNK_SIZE, 0);
            }
            d.finish(&mut out);
            assert_eq!(out, plain, "piece size {piece}");
        }
        // From an aligned offset in the middle (chunk 3 is encrypted).
        let mut d = StripeDecryptor::new(Some(StripeCipher::for_track(3_135_556)), 3 * 2048);
        let mut out = Vec::new();
        d.push(&FIXTURE_ENC[3 * 2048..], &mut out);
        d.finish(&mut out);
        assert_eq!(out, plain[3 * 2048..]);
        // Plain pass-through.
        let mut d = StripeDecryptor::new(None, 0);
        let mut out = Vec::new();
        d.push(b"abc", &mut out);
        assert_eq!(out, b"abc");
    }

    #[test]
    fn decrypting_reader_reads_and_seeks() {
        let plain = fixture_plain();
        let key = TrackKey::for_track(3_135_556);
        let mut r = DecryptingReader::new(Cursor::new(FIXTURE_ENC.to_vec()), &key).unwrap();
        assert_eq!(r.len(), plain.len() as u64);
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        assert_eq!(all, plain);

        for start in [0u64, 1, 2047, 2048, 6143, 6144, 6200, 8191, 8192, 9000] {
            r.seek(SeekFrom::Start(start)).unwrap();
            let mut buf = vec![0u8; 3000];
            let mut got = Vec::new();
            loop {
                let n = r.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            assert_eq!(got, plain[start as usize..], "from {start}");
        }
        assert_eq!(r.seek(SeekFrom::End(-10)).unwrap(), plain.len() as u64 - 10);
        assert!(r.seek(SeekFrom::Current(-100_000)).is_err());
    }
}
