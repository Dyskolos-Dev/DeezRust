//! Seekable, decrypted HTTP streams for playback, and raw encrypted streams for downloads.
//!
//! A [`TrackStream`] is a blocking `Read + Seek` over a remote file. A Tokio task downloads the
//! file with HTTP range requests, decrypts whole 2048-byte chunks and keeps them in memory as
//! sorted, non-overlapping segments. Reads are served from the segments; a read outside them
//! either waits for the running download (when it is about to get there) or restarts it at the
//! read position, so a seek never has to download what lies before it.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use dz_core::{AudioQuality, Id};
use futures_util::{Stream, StreamExt};
use reqwest::header;
use tokio::sync::Notify;

use crate::crypto::{resolve_seek, StripeCipher, StripeDecryptor, TrackKey, CHUNK_SIZE};
use crate::error::{Error, Result};

pub(crate) type ByteStream = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>;
pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A read position this far past the download position is waited for rather than fetched with
/// a new range request.
const LOOKAHEAD: u64 = 512 * 1024;
/// Failed requests in a row before the error is handed to the reader.
const MAX_RETRIES: u32 = 4;
/// A read that gets no data for this long fails.
const STALL_TIMEOUT: Duration = Duration::from_secs(90);

/// Container format of a stream, for the decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamFormat {
    Mp3,
    Flac,
    /// MP4 / M4A (AAC), used by some podcasts.
    Mp4,
    Unknown,
}

impl StreamFormat {
    pub fn from_quality(q: AudioQuality) -> Self {
        match q {
            AudioQuality::Flac => StreamFormat::Flac,
            AudioQuality::Mp3_128 | AudioQuality::Mp3_320 => StreamFormat::Mp3,
        }
    }

    /// File extension, as a decoder hint.
    pub fn extension(self) -> Option<&'static str> {
        match self {
            StreamFormat::Mp3 => Some("mp3"),
            StreamFormat::Flac => Some("flac"),
            StreamFormat::Mp4 => Some("m4a"),
            StreamFormat::Unknown => None,
        }
    }

    pub fn mime_type(self) -> Option<&'static str> {
        match self {
            StreamFormat::Mp3 => Some("audio/mpeg"),
            StreamFormat::Flac => Some("audio/flac"),
            StreamFormat::Mp4 => Some("audio/mp4"),
            StreamFormat::Unknown => None,
        }
    }

    /// Guess from a Content-Type header, else from a file name or URL path.
    pub(crate) fn guess(content_type: Option<&str>, name: Option<&str>) -> Self {
        let ct = content_type
            .map(|c| {
                c.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        match ct.as_str() {
            "audio/mpeg" | "audio/mp3" | "audio/mpeg3" => return StreamFormat::Mp3,
            "audio/flac" | "audio/x-flac" => return StreamFormat::Flac,
            "audio/mp4" | "audio/x-m4a" | "audio/m4a" | "audio/aac" | "audio/aacp" => {
                return StreamFormat::Mp4
            }
            _ => {}
        }
        let name = name
            .unwrap_or("")
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match name.rsplit_once('.').map(|(_, ext)| ext) {
            Some("mp3") => StreamFormat::Mp3,
            Some("flac") => StreamFormat::Flac,
            Some("m4a" | "mp4" | "aac") => StreamFormat::Mp4,
            _ => StreamFormat::Unknown,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Range sources

/// The answer to a range request.
pub(crate) struct RangeResponse {
    /// File offset of the body's first byte (0 when the server ignored the range).
    pub start: u64,
    /// Length of the whole file, when known.
    pub total: Option<u64>,
    pub content_type: Option<String>,
    pub body: ByteStream,
}

/// Something that serves a file from any offset.
pub(crate) trait RangeSource: Send + Sync + 'static {
    fn open(&self, start: u64) -> BoxFuture<'_, io::Result<RangeResponse>>;

    /// A name or path ending with the file extension, if any.
    fn name_hint(&self) -> Option<String> {
        None
    }
}

/// A file served over HTTP(S).
pub(crate) struct HttpSource {
    http: reqwest::Client,
    url: String,
}

impl HttpSource {
    pub(crate) fn new(http: reqwest::Client, url: String) -> Self {
        HttpSource { http, url }
    }
}

/// An HTTP failure as an I/O error, without the (signed) URL.
fn http_io_error(e: reqwest::Error) -> io::Error {
    let kind = if e.is_timeout() {
        io::ErrorKind::TimedOut
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, Error::from(e))
}

/// `bytes 100-199/1000` → (100, Some(1000)); `bytes */1000` → (1000, Some(1000)).
fn parse_content_range(v: &str) -> Option<(u64, Option<u64>)> {
    let rest = v.trim().strip_prefix("bytes")?.trim();
    let (range, total) = rest.split_once('/')?;
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    if range.trim() == "*" {
        return Some((total?, total));
    }
    let (start, _) = range.split_once('-')?;
    Some((start.trim().parse().ok()?, total))
}

impl RangeSource for HttpSource {
    fn open(&self, start: u64) -> BoxFuture<'_, io::Result<RangeResponse>> {
        Box::pin(async move {
            let mut req = self
                .http
                .get(&self.url)
                .header(header::ACCEPT_ENCODING, "identity");
            if start > 0 {
                req = req.header(header::RANGE, format!("bytes={start}-"));
            }
            let resp = req.send().await.map_err(http_io_error)?;
            let status = resp.status().as_u16();
            let content_type = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let content_range = resp
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range);
            let (start, total) = match status {
                206 => content_range.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "206 answer without a valid Content-Range",
                    )
                })?,
                200 => (0, resp.content_length()),
                416 => {
                    // Asked at or past the end: an empty body.
                    let total = content_range.and_then(|(_, t)| t);
                    let body: ByteStream = Box::pin(futures_util::stream::empty());
                    return Ok(RangeResponse {
                        start,
                        total,
                        content_type,
                        body,
                    });
                }
                401 | 403 | 410 => {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("the media URL was refused or has expired (HTTP {status})"),
                    ))
                }
                404 => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "media file not found (HTTP 404)",
                    ))
                }
                _ => {
                    return Err(io::Error::other(format!(
                        "unexpected HTTP status {status} from the media CDN"
                    )))
                }
            };
            let body: ByteStream = Box::pin(resp.bytes_stream().map(|r| r.map_err(http_io_error)));
            Ok(RangeResponse {
                start,
                total,
                content_type,
                body,
            })
        })
    }

    fn name_hint(&self) -> Option<String> {
        reqwest::Url::parse(&self.url)
            .ok()
            .map(|u| u.path().to_owned())
    }
}

fn retryable(e: &io::Error) -> bool {
    !matches!(
        e.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound | io::ErrorKind::InvalidData
    )
}

fn align_down(pos: u64) -> u64 {
    pos - pos % CHUNK_SIZE as u64
}

// ---------------------------------------------------------------------------------------------
// Shared state between the reader and the download task

struct Shared {
    state: Mutex<State>,
    /// Signalled by the download task whenever the state changes.
    ready: Condvar,
    /// Wakes the download task (a new request, or the reader went away).
    wake: Notify,
}

#[derive(Default)]
struct State {
    /// Decrypted bytes by file offset; they never overlap. Bounds are chunk-aligned for
    /// encrypted files (but for the end of the file), anywhere for plain ones.
    segments: BTreeMap<u64, Vec<u8>>,
    /// Key of the segment the download task appends to.
    active: Option<u64>,
    /// End (exclusive) of the active segment.
    fetch_pos: u64,
    /// Chunk-aligned offset the reader needs the download to restart at.
    request: Option<u64>,
    /// File length, once known.
    len: Option<u64>,
    /// A failure for the reader to report (taken once).
    error: Option<io::Error>,
    /// The download task is gone (runtime shut down).
    dead: bool,
    /// The reader is gone.
    closed: bool,
}

impl State {
    fn covering(&self, pos: u64) -> Option<(u64, &[u8])> {
        let (&start, data) = self.segments.range(..=pos).next_back()?;
        (pos < start + data.len() as u64).then_some((start, data.as_slice()))
    }

    /// Where the download must start to provide `pos`: the end of the cached run holding it.
    fn first_missing(&self, pos: u64) -> u64 {
        let mut p = align_down(pos);
        while let Some((start, data)) = self.covering(p) {
            p = start + data.len() as u64;
        }
        p
    }

    fn at_end(&self, pos: u64) -> bool {
        self.len.is_some_and(|len| pos >= len)
    }

    /// Append decrypted bytes to the active segment, up to the start of the next one (what
    /// follows is cached already, so [`State::merge_following`] can join them). Empties `out`.
    fn append(&mut self, out: &mut Vec<u8>) {
        if let Some((&next, _)) = self.segments.range(self.fetch_pos..).find(|(&start, _)| {
            // The active segment itself starts at `fetch_pos` while it is empty.
            Some(start) != self.active
        }) {
            let gap = usize::try_from(next - self.fetch_pos).unwrap_or(usize::MAX);
            out.truncate(gap);
        }
        if out.is_empty() {
            return;
        }
        if let Some(seg) = self.active.and_then(|k| self.segments.get_mut(&k)) {
            self.fetch_pos += out.len() as u64;
            seg.append(out);
        }
    }

    /// Merge the segments that start where the active one ends; true if any did.
    fn merge_following(&mut self) -> bool {
        let Some(key) = self.active else { return false };
        let mut merged = false;
        while let Some(mut next) = self.segments.remove(&self.fetch_pos) {
            self.fetch_pos += next.len() as u64;
            if let Some(seg) = self.segments.get_mut(&key) {
                seg.append(&mut next);
            }
            merged = true;
        }
        merged
    }

    /// Stop appending to the active segment (dropped if empty).
    fn leave(&mut self) {
        if let Some(key) = self.active.take() {
            if self.segments.get(&key).is_some_and(Vec::is_empty) {
                self.segments.remove(&key);
            }
        }
    }

    fn ranges(&self) -> Vec<Range<u64>> {
        let mut out: Vec<Range<u64>> = Vec::new();
        for (&start, data) in &self.segments {
            let end = start + data.len() as u64;
            match out.last_mut() {
                Some(last) if last.end == start => last.end = end,
                _ if start < end => out.push(start..end),
                _ => {}
            }
        }
        out
    }
}

fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.state.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------------------------
// Download task

enum Pumped {
    /// Continue downloading from this offset.
    Restart(u64),
    /// The file is complete up to its end.
    End,
    /// The body failed; `progressed` tells whether it produced data first.
    Failed {
        error: io::Error,
        progressed: bool,
    },
    Closed,
}

/// Marks the stream dead when the task is dropped before the reader (runtime shutdown).
struct TaskGuard(Arc<Shared>);

impl Drop for TaskGuard {
    fn drop(&mut self) {
        let mut st = lock(&self.0);
        if !st.closed {
            st.dead = true;
        }
        drop(st);
        self.0.ready.notify_all();
    }
}

/// Wait until the reader asks for a new position; `None` when it went away.
async fn wait_request(shared: &Shared) -> Option<u64> {
    loop {
        let notified = shared.wake.notified();
        {
            let mut st = lock(shared);
            if st.closed {
                return None;
            }
            if let Some(r) = st.request.take() {
                return Some(r);
            }
        }
        notified.await;
    }
}

fn report(shared: &Shared, error: io::Error) {
    let mut st = lock(shared);
    st.error = Some(error);
    drop(st);
    shared.ready.notify_all();
}

async fn download(
    shared: Arc<Shared>,
    source: Box<dyn RangeSource>,
    cipher: Option<StripeCipher>,
    first: RangeResponse,
) {
    let _guard = TaskGuard(shared.clone());
    let mut pending = Some(first);
    let mut start = 0u64;
    let mut failures = 0u32;
    loop {
        let idle = {
            let st = lock(&shared);
            if st.closed {
                return;
            }
            start = st.first_missing(start);
            st.at_end(start)
        };
        if idle {
            pending = None;
            match wait_request(&shared).await {
                Some(r) => {
                    start = r;
                    continue;
                }
                None => return,
            }
        }
        let resp = match pending.take() {
            Some(r) if r.start <= start => r,
            _ => match source.open(start).await {
                Ok(r) => r,
                Err(e) => {
                    failures += 1;
                    if failures > MAX_RETRIES || !retryable(&e) {
                        tracing::warn!(error = %e, "track download failed");
                        report(&shared, e);
                        failures = 0;
                        match wait_request(&shared).await {
                            Some(r) => start = r,
                            None => return,
                        }
                    } else {
                        tokio::time::sleep(Duration::from_millis(300 * u64::from(failures))).await;
                    }
                    continue;
                }
            },
        };
        match pump(&shared, resp, start, cipher.clone()).await {
            Pumped::Restart(at) => {
                start = at;
                failures = 0;
            }
            Pumped::End => {
                failures = 0;
                start = lock(&shared).len.unwrap_or(start);
            }
            Pumped::Failed { error, progressed } => {
                if progressed {
                    failures = 0;
                }
                failures += 1;
                // The loop resumes at the end of the cached run that holds `start`.
                if failures > MAX_RETRIES || !retryable(&error) {
                    tracing::warn!(error = %error, "track download failed");
                    report(&shared, error);
                    failures = 0;
                    match wait_request(&shared).await {
                        Some(r) => start = r,
                        None => return,
                    }
                } else {
                    tracing::debug!(error = %error, "track download interrupted, resuming");
                    tokio::time::sleep(Duration::from_millis(300 * u64::from(failures))).await;
                }
            }
            Pumped::Closed => return,
        }
    }
}

/// Stream one response into the segment that ends at `start` (or a new one).
async fn pump(
    shared: &Shared,
    mut resp: RangeResponse,
    start: u64,
    cipher: Option<StripeCipher>,
) -> Pumped {
    if resp.start > start {
        return Pumped::Failed {
            error: io::Error::new(
                io::ErrorKind::InvalidData,
                "the server answered a later range than asked",
            ),
            progressed: false,
        };
    }
    let mut skip = start - resp.start;
    {
        let mut st = lock(shared);
        if st.closed {
            return Pumped::Closed;
        }
        if st.len.is_none() {
            st.len = resp.total;
        }
        if let Some(r) = st.request {
            st.request = None;
            if st.first_missing(r) != start {
                return Pumped::Restart(r);
            }
        }
        let key = match st.segments.range(..start).next_back() {
            Some((&s, d)) if s + d.len() as u64 == start => s,
            _ => {
                st.segments.insert(start, Vec::new());
                start
            }
        };
        st.active = Some(key);
        st.fetch_pos = start;
    }
    let mut decryptor = StripeDecryptor::new(cipher, start);
    let mut out = Vec::with_capacity(64 * 1024);
    // File offset of the next body byte (after `skip`).
    let mut received = start;
    let mut progressed = false;
    loop {
        let next = tokio::select! {
            item = resp.body.next() => Some(item),
            () = shared.wake.notified() => None,
        };
        let mut st = match next {
            // Woken by the reader.
            None => {
                let mut st = lock(shared);
                if st.closed {
                    return Pumped::Closed;
                }
                if let Some(r) = st.request.take() {
                    st.leave();
                    return Pumped::Restart(r);
                }
                continue;
            }
            Some(None) => {
                let mut st = lock(shared);
                if st.len.is_none_or(|len| received >= len) {
                    decryptor.finish(&mut out);
                    st.append(&mut out);
                    if st.len.is_none() {
                        st.len = Some(received);
                    }
                    st.leave();
                    drop(st);
                    shared.ready.notify_all();
                    return Pumped::End;
                }
                st.leave();
                return Pumped::Failed {
                    error: io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the media CDN closed the connection early",
                    ),
                    progressed,
                };
            }
            Some(Some(Err(error))) => {
                lock(shared).leave();
                return Pumped::Failed { error, progressed };
            }
            Some(Some(Ok(bytes))) => {
                let mut data = &bytes[..];
                if skip > 0 {
                    let k = (skip.min(data.len() as u64)) as usize;
                    skip -= k as u64;
                    data = &data[k..];
                }
                received += data.len() as u64;
                decryptor.push(data, &mut out);
                if out.is_empty() {
                    continue;
                }
                progressed = true;
                lock(shared)
            }
        };
        if st.closed {
            return Pumped::Closed;
        }
        st.append(&mut out);
        let merged = st.merge_following();
        let outcome = if st.at_end(st.fetch_pos) {
            Some(Pumped::End)
        } else if merged {
            // What follows is cached: the body now lags behind, skip ahead.
            Some(Pumped::Restart(st.fetch_pos))
        } else {
            st.request.take().map(Pumped::Restart)
        };
        if outcome.is_some() {
            st.leave();
        }
        drop(st);
        shared.ready.notify_all();
        if let Some(outcome) = outcome {
            return outcome;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// TrackStream

/// The decrypted bytes of a track (or the bytes of an episode), as a blocking
/// `Read + Seek + Send`.
///
/// Read it from a thread that may block (a decoder thread, or `spawn_blocking`), not from an
/// async task: reads wait for the download task, which runs on the Tokio runtime the stream
/// was opened on. Dropping the stream stops the download.
pub struct TrackStream {
    shared: Arc<Shared>,
    pos: u64,
    format: StreamFormat,
    quality: Option<AudioQuality>,
    task: tokio::task::AbortHandle,
}

impl fmt::Debug for TrackStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrackStream")
            .field("format", &self.format)
            .field("quality", &self.quality)
            .field("len", &self.len())
            .field("pos", &self.pos)
            .finish()
    }
}

impl TrackStream {
    /// Open `source` (its first request is made here, so access errors surface now) and start
    /// the download task on the current Tokio runtime.
    pub(crate) async fn open(
        source: Box<dyn RangeSource>,
        cipher: Option<StripeCipher>,
        format: Option<StreamFormat>,
        quality: Option<AudioQuality>,
    ) -> Result<TrackStream> {
        let first = source.open(0).await?;
        let format = format.unwrap_or_else(|| {
            StreamFormat::guess(first.content_type.as_deref(), source.name_hint().as_deref())
        });
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                len: first.total,
                ..Default::default()
            }),
            ready: Condvar::new(),
            wake: Notify::new(),
        });
        let task = tokio::spawn(download(shared.clone(), source, cipher, first));
        Ok(TrackStream {
            shared,
            pos: 0,
            format,
            quality,
            task: task.abort_handle(),
        })
    }

    /// Container format, for the decoder.
    pub fn format(&self) -> StreamFormat {
        self.format
    }

    /// The quality actually streamed (`None` for episodes).
    pub fn quality(&self) -> Option<AudioQuality> {
        self.quality
    }

    /// Length in bytes, when the server gave it.
    pub fn len(&self) -> Option<u64> {
        lock(&self.shared).len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }

    /// Seeking anywhere needs the length; without it only `SeekFrom::End` fails.
    pub fn is_seekable(&self) -> bool {
        self.len().is_some()
    }

    /// The byte ranges downloaded so far (for a buffer bar).
    pub fn buffered(&self) -> Vec<Range<u64>> {
        lock(&self.shared).ranges()
    }
}

impl Read for TrackStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let shared = &*self.shared;
        let mut st = lock(shared);
        let mut timed_out = false;
        loop {
            if st.at_end(self.pos) {
                return Ok(0);
            }
            if let Some((start, data)) = st.covering(self.pos) {
                let at = (self.pos - start) as usize;
                let n = (data.len() - at).min(buf.len());
                buf[..n].copy_from_slice(&data[at..at + n]);
                self.pos += n as u64;
                return Ok(n);
            }
            if let Some(e) = st.error.take() {
                return Err(e);
            }
            if st.dead {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "the track download stopped",
                ));
            }
            if timed_out {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "no data from the media CDN",
                ));
            }
            let target = align_down(self.pos);
            let coming = st.active.is_some()
                && st.fetch_pos <= self.pos
                && self.pos - st.fetch_pos < LOOKAHEAD
                && st
                    .request
                    .is_none_or(|r| st.first_missing(r) == st.fetch_pos);
            if !coming && st.request != Some(target) {
                st.request = Some(target);
                shared.wake.notify_one();
            }
            let (guard, wait) = shared
                .ready
                .wait_timeout(st, STALL_TIMEOUT)
                .unwrap_or_else(|e| e.into_inner());
            st = guard;
            timed_out = wait.timed_out();
        }
    }
}

impl Seek for TrackStream {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let len = self.len();
        self.pos = resolve_seek(to, self.pos, len)?;
        Ok(self.pos)
    }
}

impl Drop for TrackStream {
    fn drop(&mut self) {
        lock(&self.shared).closed = true;
        self.shared.wake.notify_one();
        self.task.abort();
    }
}

// ---------------------------------------------------------------------------------------------
// EncryptedSource

/// A track's file exactly as Deezer serves it (encrypted), for dz-offline to store, with what
/// it needs to decrypt it later ([`crate::DecryptingReader`] or [`crate::StripeCipher`]).
pub struct EncryptedSource {
    pub track_id: Id,
    pub quality: AudioQuality,
    pub format: StreamFormat,
    /// The cipher key; `None` when Deezer served the file in clear.
    pub key: Option<TrackKey>,
    /// Length of the whole file, when known.
    pub len: Option<u64>,
    /// File offset of the first byte [`EncryptedSource::next_chunk`] yields.
    pub offset: u64,
    skip: u64,
    body: ByteStream,
}

impl fmt::Debug for EncryptedSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedSource")
            .field("track_id", &self.track_id)
            .field("quality", &self.quality)
            .field("format", &self.format)
            .field("encrypted", &self.key.is_some())
            .field("len", &self.len)
            .field("offset", &self.offset)
            .finish_non_exhaustive()
    }
}

impl EncryptedSource {
    pub(crate) async fn open(
        source: &dyn RangeSource,
        track_id: Id,
        quality: AudioQuality,
        key: Option<TrackKey>,
        offset: u64,
    ) -> Result<EncryptedSource> {
        let resp = source.open(offset).await?;
        if resp.start > offset {
            return Err(Error::Decode(
                "the server answered a later range than asked".to_owned(),
            ));
        }
        Ok(EncryptedSource {
            track_id,
            quality,
            format: StreamFormat::from_quality(quality),
            key,
            len: resp.total,
            offset,
            skip: offset - resp.start,
            body: resp.body,
        })
    }

    /// The next bytes of the file, in order; `None` at the end.
    pub async fn next_chunk(&mut self) -> Option<Result<Bytes>> {
        loop {
            let mut bytes = match self.body.next().await? {
                Ok(b) => b,
                Err(e) => return Some(Err(e.into())),
            };
            if self.skip > 0 {
                let k = self.skip.min(bytes.len() as u64) as usize;
                self.skip -= k as u64;
                bytes = bytes.slice(k..);
                if bytes.is_empty() {
                    continue;
                }
            }
            return Some(Ok(bytes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::tests::encrypt_stripe;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const TRACK: u64 = 3_135_556;

    fn plain(len: usize) -> Vec<u8> {
        let mut x: u32 = 0x1234_5678;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            })
            .collect()
    }

    fn encrypted(plain: &[u8]) -> Vec<u8> {
        let mut data = plain.to_vec();
        encrypt_stripe(&TrackKey::for_track(TRACK), &mut data);
        data
    }

    struct MemSource {
        data: Arc<Vec<u8>>,
        piece: usize,
        honor_range: bool,
        known_len: bool,
        /// Fail once, the first time a body reaches this offset.
        fail_at: Mutex<Option<u64>>,
        opens: Arc<AtomicUsize>,
        starts: Arc<Mutex<Vec<u64>>>,
        /// When set, each piece of a body that starts at 0 waits for a permit.
        gate: Option<Arc<tokio::sync::Semaphore>>,
    }

    impl MemSource {
        fn new(data: Vec<u8>) -> Self {
            MemSource {
                data: Arc::new(data),
                piece: 1000,
                honor_range: true,
                known_len: true,
                fail_at: Mutex::new(None),
                opens: Arc::new(AtomicUsize::new(0)),
                starts: Arc::new(Mutex::new(Vec::new())),
                gate: None,
            }
        }
    }

    impl RangeSource for MemSource {
        fn open(&self, start: u64) -> BoxFuture<'_, io::Result<RangeResponse>> {
            Box::pin(async move {
                self.opens.fetch_add(1, Ordering::SeqCst);
                self.starts.lock().unwrap().push(start);
                let len = self.data.len() as u64;
                let from = if self.honor_range { start.min(len) } else { 0 };
                let data = self.data.clone();
                let piece = self.piece as u64;
                let fail_at = self.fail_at.lock().unwrap().take();
                let gate = if from == 0 { self.gate.clone() } else { None };
                let body = futures_util::stream::unfold((from, fail_at), move |(pos, fail)| {
                    let data = data.clone();
                    let gate = gate.clone();
                    async move {
                        if let Some(gate) = gate {
                            gate.acquire().await.unwrap().forget();
                        }
                        if pos >= len {
                            return None;
                        }
                        if let Some(f) = fail {
                            if pos >= f {
                                let e =
                                    io::Error::new(io::ErrorKind::ConnectionReset, "test reset");
                                return Some((Err(e), (u64::MAX, None)));
                            }
                        }
                        tokio::task::yield_now().await;
                        let end = (pos + piece).min(len);
                        Some((
                            Ok(Bytes::copy_from_slice(&data[pos as usize..end as usize])),
                            (end, fail),
                        ))
                    }
                });
                Ok(RangeResponse {
                    start: from,
                    total: self.known_len.then_some(len),
                    content_type: Some("audio/mpeg".to_owned()),
                    body: Box::pin(body),
                })
            })
        }
    }

    async fn open(source: MemSource, encrypted: bool) -> TrackStream {
        let cipher = encrypted.then(|| StripeCipher::for_track(TRACK));
        TrackStream::open(Box::new(source), cipher, None, Some(AudioQuality::Mp3_320))
            .await
            .unwrap()
    }

    /// Run blocking reads off the runtime's workers, as a decoder thread would.
    async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        tokio::task::spawn_blocking(f).await.unwrap()
    }

    fn read_n(s: &mut TrackStream, n: usize) -> Vec<u8> {
        let mut out = vec![0u8; n];
        let mut got = 0;
        while got < n {
            let k = s.read(&mut out[got..]).unwrap();
            if k == 0 {
                break;
            }
            got += k;
        }
        out.truncate(got);
        out
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sequential_read_decrypts_everything() {
        let p = plain(300_001);
        let s = open(MemSource::new(encrypted(&p)), true).await;
        assert_eq!(s.len(), Some(300_001));
        assert_eq!(s.format(), StreamFormat::Mp3);
        let got = blocking(move || {
            let mut s = s;
            let mut all = Vec::new();
            s.read_to_end(&mut all).unwrap();
            (all, s.buffered())
        })
        .await;
        assert_eq!(got.0, p);
        assert_eq!(got.1, vec![0..300_001]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn seeks_anywhere() {
        let p = plain(1_500_003);
        let s = open(MemSource::new(encrypted(&p)), true).await;
        let p2 = p.clone();
        blocking(move || {
            let mut s = s;
            for &pos in &[
                0u64, 5, 2047, 2048, 6144, 1_400_000, 1_200_001, 700_000, 10, 1_499_000, 1_500_000,
            ] {
                s.seek(SeekFrom::Start(pos)).unwrap();
                let got = read_n(&mut s, 9_000);
                let end = (pos as usize + 9_000).min(p2.len());
                assert_eq!(got, p2[pos as usize..end], "at {pos}");
            }
            assert_eq!(s.seek(SeekFrom::End(-3)).unwrap(), 1_500_000);
            assert_eq!(read_n(&mut s, 10), p2[1_500_000..]);
            assert_eq!(read_n(&mut s, 10), Vec::<u8>::new(), "EOF");
            // Everything read is now readable again, in any order.
            s.seek(SeekFrom::Start(0)).unwrap();
            let mut all = Vec::new();
            s.read_to_end(&mut all).unwrap();
            assert_eq!(all, p2);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn far_seek_does_not_download_the_middle() {
        let p = plain(4_000_000);
        let mut src = MemSource::new(encrypted(&p));
        src.piece = 4096;
        // The download from 0 stalls: only a range request can serve the seek.
        let gate = Arc::new(tokio::sync::Semaphore::new(2));
        src.gate = Some(gate.clone());
        let starts = src.starts.clone();
        let s = open(src, true).await;
        let p2 = p.clone();
        let buffered = blocking(move || {
            let mut s = s;
            s.seek(SeekFrom::Start(3_900_000)).unwrap();
            let got = read_n(&mut s, 50_000);
            assert_eq!(got, p2[3_900_000..3_950_000]);
            s.buffered()
        })
        .await;
        let starts = starts.lock().unwrap().clone();
        assert_eq!(
            starts,
            [0, align_down(3_900_000)],
            "one range request at the seek target"
        );
        assert!(buffered.iter().any(|r| r.contains(&3_900_000)));
        assert!(
            !buffered.iter().any(|r| r.contains(&2_000_000)),
            "the middle was not fetched: {buffered:?}"
        );
        drop(gate);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn server_ignoring_ranges_still_works() {
        let p = plain(200_000);
        let mut src = MemSource::new(encrypted(&p));
        src.honor_range = false;
        let s = open(src, true).await;
        let p2 = p.clone();
        blocking(move || {
            let mut s = s;
            for &pos in &[150_000u64, 3, 100_000] {
                s.seek(SeekFrom::Start(pos)).unwrap();
                assert_eq!(
                    read_n(&mut s, 20_000),
                    p2[pos as usize..pos as usize + 20_000],
                    "at {pos}"
                );
            }
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn recovers_from_a_dropped_connection() {
        let p = plain(250_000);
        let src = MemSource::new(encrypted(&p));
        *src.fail_at.lock().unwrap() = Some(100_000);
        let opens = src.opens.clone();
        let s = open(src, true).await;
        let all = blocking(move || {
            let mut s = s;
            let mut all = Vec::new();
            s.read_to_end(&mut all).unwrap();
            all
        })
        .await;
        assert_eq!(all, p);
        assert!(
            opens.load(Ordering::SeqCst) >= 2,
            "resumed with a new request"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn plain_stream_with_unknown_length() {
        let p = plain(70_000);
        let mut src = MemSource::new(p.clone());
        src.known_len = false;
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        src.gate = Some(gate.clone());
        let s = open(src, false).await;
        assert!(!s.is_seekable());
        let p2 = p.clone();
        blocking(move || {
            let mut s = s;
            assert!(s.seek(SeekFrom::End(0)).is_err(), "no length yet");
            gate.add_permits(1_000);
            let mut all = Vec::new();
            s.read_to_end(&mut all).unwrap();
            assert_eq!(all, p2);
            assert_eq!(s.len(), Some(70_000), "length learnt at the end");
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropping_stops_the_download() {
        let p = plain(2_000_000);
        let s = open(MemSource::new(encrypted(&p)), true).await;
        let shared = s.shared.clone();
        drop(s);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(lock(&shared).closed);
        // Only the drop's own reference may remain once the task has ended.
        for _ in 0..100 {
            if Arc::strong_count(&shared) == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the download task did not stop");
    }

    #[tokio::test]
    async fn encrypted_source_resumes_at_offset() {
        let p = plain(50_000);
        let enc = encrypted(&p);
        for honor_range in [true, false] {
            let mut src = MemSource::new(enc.clone());
            src.honor_range = honor_range;
            let key = TrackKey::for_track(TRACK);
            let mut es =
                EncryptedSource::open(&src, TRACK, AudioQuality::Mp3_320, Some(key), 12_345)
                    .await
                    .unwrap();
            assert_eq!(es.offset, 12_345);
            let mut got = Vec::new();
            while let Some(chunk) = es.next_chunk().await {
                got.extend_from_slice(&chunk.unwrap());
            }
            assert_eq!(got, enc[12_345..], "honor_range {honor_range}");
            // Decrypting the stored file gives the plain track.
            let mut file = enc[..12_345].to_vec();
            file.extend_from_slice(&got);
            let mut r = crate::crypto::DecryptingReader::new(io::Cursor::new(file), &key).unwrap();
            let mut all = Vec::new();
            r.read_to_end(&mut all).unwrap();
            assert_eq!(all, p);
        }
    }

    #[test]
    fn content_range_and_format_guess() {
        assert_eq!(
            parse_content_range("bytes 100-199/1000"),
            Some((100, Some(1000)))
        );
        assert_eq!(parse_content_range("bytes 0-0/*"), Some((0, None)));
        assert_eq!(
            parse_content_range("bytes */1000"),
            Some((1000, Some(1000)))
        );
        assert_eq!(parse_content_range("items 1-2/3"), None);
        assert_eq!(
            StreamFormat::guess(Some("audio/mpeg; charset=x"), None),
            StreamFormat::Mp3
        );
        assert_eq!(
            StreamFormat::guess(Some("application/octet-stream"), Some("/a/b/ep.m4a?x=1")),
            StreamFormat::Mp4
        );
        assert_eq!(
            StreamFormat::guess(None, Some("/x.flac")),
            StreamFormat::Flac
        );
        assert_eq!(StreamFormat::guess(None, None), StreamFormat::Unknown);
        assert_eq!(
            StreamFormat::from_quality(AudioQuality::Flac).extension(),
            Some("flac")
        );
    }

    #[test]
    fn state_bookkeeping() {
        let mut st = State::default();
        st.segments.insert(0, vec![0; 4096]);
        st.segments.insert(8192, vec![0; 2048]);
        assert_eq!(st.first_missing(0), 4096);
        assert_eq!(st.first_missing(5000), 4096);
        assert_eq!(st.first_missing(9000), 10_240);
        st.active = Some(0);
        st.fetch_pos = 4096;
        st.append(&mut vec![1; 4096]);
        assert!(st.merge_following());
        assert_eq!(st.fetch_pos, 10_240);
        assert_eq!(st.ranges(), vec![0..10_240]);
        st.segments.insert(20_480, Vec::new());
        st.active = Some(20_480);
        st.leave();
        assert!(!st.segments.contains_key(&20_480));
    }

    #[test]
    fn append_stops_at_the_next_segment() {
        // A network piece rarely ends where the next cached segment starts.
        let mut st = State::default();
        st.segments.insert(0, vec![0; 2048]);
        st.segments.insert(6144, vec![2; 4096]);
        st.active = Some(0);
        st.fetch_pos = 2048;
        let mut out = vec![1; 16_384];
        st.append(&mut out);
        assert_eq!(st.fetch_pos, 6144);
        assert!(st.merge_following());
        assert_eq!(st.fetch_pos, 10_240);
        assert_eq!(st.ranges(), vec![0..10_240]);
        assert_eq!(st.segments.len(), 1);
        assert_eq!(st.covering(6143).unwrap().1[6143], 1);
        assert_eq!(st.covering(6144).unwrap().1[6144], 2);
        // A new, still empty active segment does not stop itself.
        st.segments.insert(20_480, Vec::new());
        st.active = Some(20_480);
        st.fetch_pos = 20_480;
        st.append(&mut vec![3; 2048]);
        assert_eq!(st.ranges(), vec![0..10_240, 20_480..22_528]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn seeking_back_and_forth_joins_the_segments() {
        let p = plain(600_000);
        let mut src = MemSource::new(encrypted(&p));
        src.piece = 16_384;
        let s = open(src, true).await;
        let p2 = p.clone();
        blocking(move || {
            let mut s = s;
            for &pos in &[500_000u64, 301_000, 100_000, 0] {
                s.seek(SeekFrom::Start(pos)).unwrap();
                assert_eq!(
                    read_n(&mut s, 5_000),
                    p2[pos as usize..pos as usize + 5_000]
                );
            }
            let mut all = p2[..5_000].to_vec();
            s.read_to_end(&mut all).unwrap();
            assert_eq!(all, p2);
            let st = lock(&s.shared);
            let mut end = 0;
            for (&start, data) in &st.segments {
                assert!(start >= end, "segments overlap at {start}");
                end = start + data.len() as u64;
            }
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn plain_stream_resumes_at_any_offset() {
        // Pieces of 1000 bytes: the resumed request does not start on a chunk boundary.
        let p = plain(250_000);
        let src = MemSource::new(p.clone());
        *src.fail_at.lock().unwrap() = Some(101_000);
        let starts = src.starts.clone();
        let s = open(src, false).await;
        let all = blocking(move || {
            let mut s = s;
            let mut all = Vec::new();
            s.read_to_end(&mut all).unwrap();
            all
        })
        .await;
        assert_eq!(all, p);
        assert_eq!(*starts.lock().unwrap(), [0, 101_000]);
    }

    #[test]
    fn stream_fits_the_player() {
        // dz-player wants `Read + Seek + Send + Sync`.
        fn check<T: Read + Seek + Send + Sync + 'static>() {}
        check::<TrackStream>();
    }
}
