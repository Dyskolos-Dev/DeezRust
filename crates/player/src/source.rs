//! Where the audio bytes come from. The player does not know Deezer: the app hands it a
//! [`SourceProvider`] that turns a [`Track`] into a readable, seekable byte stream.
use dz_core::model::Track;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// A readable, seekable byte stream the player can decode (a file, a decrypted download…).
pub trait MediaRead: Read + Seek + Send + Sync {}
impl<T: Read + Seek + Send + Sync> MediaRead for T {}

/// The error a [`SourceProvider`] returns; its text reaches the UI in [`crate::PlayerEvent::Error`].
pub type SourceError = Box<dyn std::error::Error + Send + Sync>;

/// One opened track: the encoded bytes, plus what is known about them.
pub struct MediaSource {
    pub reader: Box<dyn MediaRead>,
    /// Container/codec hint, as a file extension: "mp3" or "flac". Probing works without it.
    pub format_hint: Option<String>,
    /// Total length in bytes, when known (helps seeking and duration estimates).
    pub byte_len: Option<u64>,
}

impl MediaSource {
    pub fn new(reader: impl MediaRead + 'static) -> Self {
        Self {
            reader: Box::new(reader),
            format_hint: None,
            byte_len: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.format_hint = Some(hint.into());
        self
    }

    pub fn with_byte_len(mut self, len: u64) -> Self {
        self.byte_len = Some(len);
        self
    }

    /// Opens a local file, using its extension as the format hint.
    pub fn from_file(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref();
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut source = Self::new(file).with_byte_len(len);
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            source = source.with_hint(ext.to_ascii_lowercase());
        }
        Ok(source)
    }
}

impl std::fmt::Debug for MediaSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaSource")
            .field("format_hint", &self.format_hint)
            .field("byte_len", &self.byte_len)
            .finish_non_exhaustive()
    }
}

/// Opens the stream of a track. Called on a worker thread, never on the audio thread, so it may
/// block (network, decryption setup…). It is called again for each play of a track and when a
/// track is pre-loaded for gapless playback or a crossfade.
pub trait SourceProvider: Send + Sync + 'static {
    fn open(&self, track: &Track) -> Result<MediaSource, SourceError>;
}

impl<F> SourceProvider for F
where
    F: Fn(&Track) -> Result<MediaSource, SourceError> + Send + Sync + 'static,
{
    fn open(&self, track: &Track) -> Result<MediaSource, SourceError> {
        self(track)
    }
}

/// Adapts a [`MediaSource`] to symphonia's `MediaSource`.
pub(crate) struct SymphoniaSource {
    reader: Box<dyn MediaRead>,
    len: Option<u64>,
}

impl SymphoniaSource {
    pub(crate) fn new(source: MediaSource) -> Self {
        Self {
            reader: source.reader,
            len: source.byte_len,
        }
    }
}

impl Read for SymphoniaSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reader.read(buf)
    }
}

impl Seek for SymphoniaSource {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.reader.seek(pos)
    }
}

impl symphonia::core::io::MediaSource for SymphoniaSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}
