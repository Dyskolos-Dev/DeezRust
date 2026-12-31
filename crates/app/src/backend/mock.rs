//! A backend made of fake data, with a simulated player and download manager.
use super::mock_data::{self, Catalog};
use super::{
    Backend, BackendError, BackendEvent, BackendResult, DownloadAction, DownloadItem, DownloadKey,
    DownloadState, DownloadTarget, Downloads, Fut, Hold, LibraryItem, OfflineLibrary,
    PlayerCommand, PlayerEvent, RepeatMode, RgbaImage, SignedIn, UpdateStatus,
};
use dz_core::settings::UpdateChannel;
use dz_core::{
    Album, Artist, Id, Lyrics, Picture, Playlist, Podcast, SearchResults, Section, Settings, Track,
    User, UserRef,
};
use iced::futures::stream::{self, BoxStream, StreamExt};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

pub struct MockBackend {
    catalog: Arc<Catalog>,
    state: Arc<Mutex<State>>,
    events: broadcast::Sender<BackendEvent>,
    english: Arc<AtomicBool>,
    /// Added to every reply, to show loading states.
    latency: Duration,
}

struct State {
    logged_in: bool,
    favourites: Vec<Track>,
    playlists: Vec<Playlist>,
    albums: Vec<Album>,
    artists: Vec<Artist>,
    history: Vec<Track>,
    queue: Vec<Track>,
    index: Option<usize>,
    playing: bool,
    position_ms: u64,
    volume: f32,
    shuffle: bool,
    repeat: RepeatMode,
    downloads: Vec<MockDownload>,
    downloads_paused: bool,
    concurrent: usize,
    update: UpdateStatus,
}

/// A download and what it brings.
struct MockDownload {
    item: DownloadItem,
    target: DownloadTarget,
}

impl MockDownload {
    fn tracks(&self) -> &[Track] {
        match &self.target {
            DownloadTarget::Track(t) => std::slice::from_ref(t),
            DownloadTarget::Album(a) => &a.tracks,
            DownloadTarget::Playlist(p) => &p.tracks,
        }
    }

    /// The tracks that are there, and those that are not.
    fn split(&self) -> (&[Track], &[Track]) {
        let tracks = self.tracks();
        tracks.split_at((self.item.tracks_done as usize).min(tracks.len()))
    }
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new(Duration::from_millis(220))
    }
}

impl MockBackend {
    pub fn new(latency: Duration) -> Self {
        let catalog = mock_data::build();
        let queue = catalog.playlists[1].tracks.clone();
        let favourites = catalog.playlists[0].tracks.clone();
        let mut state = State {
            logged_in: true,
            favourites,
            playlists: catalog.playlists.clone(),
            albums: catalog.albums.iter().step_by(2).cloned().collect(),
            artists: catalog.artists.clone(),
            history: catalog.sample(7, 40),
            queue,
            index: Some(0),
            playing: false,
            position_ms: 42_000,
            volume: 0.8,
            shuffle: false,
            repeat: RepeatMode::Off,
            downloads: Vec::new(),
            downloads_paused: false,
            concurrent: 3,
            update: UpdateStatus::Idle,
        };
        // A believable download history: two finished, one running, one waiting, one failed.
        let seeds = [
            (DownloadTarget::Album(catalog.albums[0].clone()), 1.0),
            (DownloadTarget::Playlist(catalog.playlists[2].clone()), 1.0),
            (DownloadTarget::Album(catalog.albums[4].clone()), 0.35),
            (DownloadTarget::Playlist(catalog.playlists[5].clone()), 0.0),
            (DownloadTarget::Album(catalog.albums[7].clone()), -1.0),
        ];
        for (target, progress) in seeds {
            state.enqueue_download(target);
            let item = &mut state.downloads[0].item;
            if progress >= 1.0 {
                item.progress = 1.0;
                item.tracks_done = item.tracks_total;
                item.state = DownloadState::Done;
            } else if progress > 0.0 {
                item.progress = progress;
                item.tracks_done = (item.tracks_total as f32 * progress) as u32;
                item.state = DownloadState::Downloading;
            } else if progress < 0.0 {
                item.progress = 0.6;
                item.tracks_done = (item.tracks_total as f32 * 0.6) as u32;
                item.state = DownloadState::Failed("Connexion interrompue".into());
            }
        }
        Self {
            catalog: Arc::new(catalog),
            state: Arc::new(Mutex::new(state)),
            events: broadcast::channel(256).0,
            english: Arc::new(AtomicBool::new(false)),
            latency,
        }
    }

    fn english(&self) -> bool {
        self.english.load(Ordering::Relaxed)
    }

    fn msg(&self, fr: &str, en: &str) -> BackendError {
        BackendError::new(if self.english() { en } else { fr })
    }

    fn reply<T: Send + 'static>(&self, value: BackendResult<T>) -> Fut<T> {
        let latency = self.latency;
        Box::pin(async move {
            if !latency.is_zero() {
                tokio::time::sleep(latency).await;
            }
            value
        })
    }

    fn with_state<R>(&self, f: impl FnOnce(&mut State) -> (R, Vec<BackendEvent>)) -> R {
        let (result, events) = {
            let mut state = self.state.lock().expect("mock state poisoned");
            f(&mut state)
        };
        for event in events {
            // No receiver yet is fine: the UI reads the state when it subscribes.
            let _ = self.events.send(event);
        }
        result
    }

    fn set_update(&self, status: UpdateStatus) {
        self.with_state(|s| {
            s.update = status.clone();
            ((), vec![BackendEvent::Update(status)])
        });
    }

    fn change_playlist(&self, id: Id, change: impl FnOnce(&mut Playlist)) -> Fut<()> {
        let found = self.with_state(|s| {
            let found = s.playlists.iter_mut().find(|p| p.id == id).map(|p| {
                change(p);
                p.track_count = p.tracks.len() as u32;
            });
            (found, Vec::new())
        });
        self.reply(found.ok_or_else(|| self.msg("Playlist introuvable", "Playlist not found")))
    }

    fn find<T: Clone + Send + 'static>(
        &self,
        items: &[T],
        pred: impl Fn(&T) -> bool,
        what: (&str, &str),
    ) -> Fut<T> {
        let found = items
            .iter()
            .find(|i| pred(i))
            .cloned()
            .ok_or_else(|| self.msg(what.0, what.1));
        self.reply(found)
    }
}

impl State {
    fn current(&self) -> Option<&Track> {
        self.index.and_then(|i| self.queue.get(i))
    }

    fn duration_ms(&self) -> u64 {
        self.current()
            .map(|t| u64::from(t.duration_secs) * 1000)
            .unwrap_or(0)
    }

    fn queue_events(&self) -> Vec<BackendEvent> {
        vec![
            BackendEvent::Player(PlayerEvent::Queue {
                tracks: self.queue.clone(),
                index: self.index,
            }),
            BackendEvent::Player(PlayerEvent::TrackChanged(
                self.current().cloned().map(Box::new),
            )),
            BackendEvent::Player(PlayerEvent::Playing(self.playing)),
            self.position_event(),
        ]
    }

    fn position_event(&self) -> BackendEvent {
        BackendEvent::Player(PlayerEvent::Position {
            position_ms: self.position_ms,
            duration_ms: self.duration_ms(),
        })
    }

    fn snapshot(&self) -> Vec<BackendEvent> {
        let mut events = self.queue_events();
        events.push(BackendEvent::Player(PlayerEvent::Volume(self.volume)));
        events.push(BackendEvent::Player(PlayerEvent::Shuffle(self.shuffle)));
        events.push(BackendEvent::Player(PlayerEvent::Repeat(self.repeat)));
        events.push(BackendEvent::Update(self.update.clone()));
        events.push(self.downloads_event());
        events
    }

    fn downloads_event(&self) -> BackendEvent {
        let ids = |tracks: &[Track]| tracks.iter().map(|t| t.id).collect::<Vec<_>>();
        let there = self.downloads.iter().flat_map(|d| ids(d.split().0));
        let active = self.downloads.iter().filter(|d| d.item.state.is_active());
        let sizes = self.downloads.iter().map(|d| {
            let part = f64::from(d.item.tracks_done) / f64::from(d.item.tracks_total.max(1));
            (d.item.size_bytes as f64 * part) as u64
        });
        BackendEvent::Downloads(Downloads {
            items: self.downloads.iter().map(|d| d.item.clone()).collect(),
            hold: self.downloads_paused.then_some(Hold::User),
            used_bytes: sizes.sum(),
            tracks: Arc::new(there.collect::<HashSet<_>>()),
            pending: Arc::new(active.flat_map(|d| ids(d.split().1)).collect()),
        })
    }

    fn go_to(&mut self, index: Option<usize>) -> Vec<BackendEvent> {
        self.index = index;
        self.position_ms = 0;
        if index.is_none() {
            self.playing = false;
        }
        self.queue_events()
    }

    fn next(&mut self, automatic: bool) -> Vec<BackendEvent> {
        let Some(i) = self.index else {
            return Vec::new();
        };
        if automatic && self.repeat == RepeatMode::One {
            self.position_ms = 0;
            return vec![self.position_event()];
        }
        let next = if self.shuffle && self.queue.len() > 1 {
            let mut rng = mock_data::Rng::new(i as u64 + self.position_ms);
            let mut n = rng.range(0, self.queue.len() as u64) as usize;
            if n == i {
                n = (n + 1) % self.queue.len();
            }
            Some(n)
        } else if i + 1 < self.queue.len() {
            Some(i + 1)
        } else if self.repeat == RepeatMode::All || !automatic {
            Some(0)
        } else {
            None
        };
        self.go_to(next)
    }

    fn apply(&mut self, command: PlayerCommand) -> Vec<BackendEvent> {
        match command {
            PlayerCommand::Play { tracks, start, .. } => {
                self.queue = tracks;
                self.playing = !self.queue.is_empty();
                let start = (start < self.queue.len()).then_some(start);
                self.go_to(start)
            }
            PlayerCommand::TogglePause => {
                if self.current().is_some() {
                    self.playing = !self.playing;
                }
                vec![BackendEvent::Player(PlayerEvent::Playing(self.playing))]
            }
            PlayerCommand::Next => self.next(false),
            PlayerCommand::Previous => {
                if self.position_ms > 3_000 {
                    self.position_ms = 0;
                    vec![self.position_event()]
                } else {
                    let prev = self.index.map(|i| i.saturating_sub(1));
                    self.go_to(prev)
                }
            }
            PlayerCommand::Seek(ms) => {
                self.position_ms = ms.min(self.duration_ms());
                vec![self.position_event()]
            }
            PlayerCommand::SetVolume(v) => {
                self.volume = v.clamp(0.0, 1.0);
                vec![BackendEvent::Player(PlayerEvent::Volume(self.volume))]
            }
            PlayerCommand::SetShuffle(on) => {
                self.shuffle = on;
                vec![BackendEvent::Player(PlayerEvent::Shuffle(on))]
            }
            PlayerCommand::SetRepeat(mode) => {
                self.repeat = mode;
                vec![BackendEvent::Player(PlayerEvent::Repeat(mode))]
            }
            PlayerCommand::Enqueue(tracks) => {
                self.queue.extend(tracks);
                if self.index.is_none() && !self.queue.is_empty() {
                    return self.go_to(Some(0));
                }
                self.queue_events()
            }
            PlayerCommand::PlayNext(tracks) => {
                let at = self.index.map(|i| i + 1).unwrap_or(0).min(self.queue.len());
                self.queue.splice(at..at, tracks);
                if self.index.is_none() && !self.queue.is_empty() {
                    return self.go_to(Some(0));
                }
                self.queue_events()
            }
            PlayerCommand::JumpTo(i) => {
                if i < self.queue.len() {
                    self.playing = true;
                    self.go_to(Some(i))
                } else {
                    Vec::new()
                }
            }
            PlayerCommand::RemoveFromQueue(i) => {
                if i >= self.queue.len() {
                    return Vec::new();
                }
                self.queue.remove(i);
                match self.index {
                    Some(cur) if cur == i => {
                        let next = (i < self.queue.len()).then_some(i);
                        self.go_to(next)
                    }
                    Some(cur) if cur > i => {
                        self.index = Some(cur - 1);
                        self.queue_events()
                    }
                    _ => self.queue_events(),
                }
            }
            PlayerCommand::MoveInQueue { from, to } => {
                let len = self.queue.len();
                if from >= len || to >= len || from == to {
                    return Vec::new();
                }
                let track = self.queue.remove(from);
                self.queue.insert(to, track);
                self.index = self.index.map(|i| match i {
                    i if i == from => to,
                    i if from < i && i <= to => i - 1,
                    i if to <= i && i < from => i + 1,
                    i => i,
                });
                self.queue_events()
            }
            PlayerCommand::ClearUpcoming => {
                self.queue.truncate(self.index.map_or(0, |i| i + 1));
                self.queue_events()
            }
            PlayerCommand::SetOutputDevice(_) => Vec::new(),
        }
    }

    /// Puts a download first in the list; what is there already only starts again.
    fn enqueue_download(&mut self, target: DownloadTarget) {
        let names = |artists: &[dz_core::ArtistRef]| {
            let names: Vec<_> = artists.iter().map(|a| a.name.as_str()).collect();
            names.join(", ")
        };
        let (key, title, subtitle, picture) = match &target {
            DownloadTarget::Track(t) => (
                DownloadKey::Track(t.id),
                t.title.clone(),
                t.artist_names(),
                t.album.cover.clone(),
            ),
            DownloadTarget::Album(a) => (
                DownloadKey::Album(a.id),
                a.title.clone(),
                names(&a.artists),
                a.cover.clone(),
            ),
            DownloadTarget::Playlist(p) => (
                DownloadKey::Playlist(p.id),
                p.title.clone(),
                p.creator
                    .as_ref()
                    .map(|c| c.name.clone())
                    .unwrap_or_default(),
                p.picture.clone(),
            ),
        };
        self.downloads.retain(|d| d.item.key != key);
        let item = DownloadItem {
            key,
            title,
            subtitle,
            picture,
            tracks_total: 0,
            tracks_done: 0,
            progress: 0.0,
            size_bytes: 0,
            state: DownloadState::Queued,
        };
        let mut download = MockDownload { item, target };
        let secs = download.tracks().iter().map(|t| u64::from(t.duration_secs));
        download.item.size_bytes = secs.sum::<u64>() * 40_000;
        download.item.tracks_total = download.tracks().len() as u32;
        self.downloads.insert(0, download);
    }

    /// Advance the simulated clock.
    fn tick(&mut self, elapsed: Duration) -> Vec<BackendEvent> {
        let mut events = Vec::new();
        if self.playing && self.current().is_some() {
            self.position_ms += elapsed.as_millis() as u64;
            if self.position_ms >= self.duration_ms() {
                events.extend(self.next(true));
            } else {
                events.push(self.position_event());
            }
        }

        let mut changed = false;
        let mut active = 0;
        // The oldest first.
        for d in self.downloads.iter_mut().rev() {
            if self.downloads_paused || active >= self.concurrent {
                break;
            }
            let item = &mut d.item;
            match item.state {
                DownloadState::Queued => {
                    item.state = DownloadState::Downloading;
                    changed = true;
                    active += 1;
                }
                DownloadState::Downloading => {
                    active += 1;
                    let total = item.tracks_total.max(1) as f32;
                    item.progress =
                        (item.progress + elapsed.as_secs_f32() / (total * 1.5)).min(1.0);
                    item.tracks_done = (item.progress * total) as u32;
                    if item.progress >= 1.0 {
                        item.tracks_done = item.tracks_total;
                        item.state = DownloadState::Done;
                    }
                    changed = true;
                }
                _ => {}
            }
        }
        if let UpdateStatus::Downloading { version, progress } = &mut self.update {
            *progress += elapsed.as_secs_f32() / 4.0;
            if *progress >= 1.0 {
                self.update = UpdateStatus::Ready {
                    version: version.clone(),
                    notes: String::new(),
                };
            }
            events.push(BackendEvent::Update(self.update.clone()));
        }
        if changed {
            events.push(self.downloads_event());
        }
        events
    }
}

fn contains(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(needle)
}

/// A cover-like abstract picture, derived from the picture's md5.
pub fn generate_picture(picture: &Picture, size: u32) -> RgbaImage {
    let size = size.clamp(16, 512);
    let mut rng =
        mock_data::Rng::new(picture.md5.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        }));
    let hue_a = rng.range(0, 360) as f32;
    let hue_b = (hue_a + rng.range(40, 160) as f32) % 360.0;
    let a = hsv(hue_a, 0.70, 0.85);
    let b = hsv(hue_b, 0.75, 0.35);
    let accent = hsv((hue_a + 180.0) % 360.0, 0.45, 0.95);
    let cx = rng.range(20, 80) as f32 / 100.0;
    let cy = rng.range(20, 80) as f32 / 100.0;
    let radius = rng.range(18, 38) as f32 / 100.0;
    let rings = picture.kind == "artist" || picture.kind == "user";
    let stripes = rng.range(0, 3) == 0;

    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let u = x as f32 / size as f32;
            let v = y as f32 / size as f32;
            let t = ((u + v) / 2.0).clamp(0.0, 1.0);
            let mut c = lerp3(a, b, t);
            let d = ((u - cx).powi(2) + (v - cy).powi(2)).sqrt();
            if rings {
                let glow = (1.0 - (d / 0.75)).clamp(0.0, 1.0).powf(1.6);
                c = lerp3(c, accent, glow * 0.55);
            } else if d < radius {
                let edge = ((radius - d) / 0.02).clamp(0.0, 1.0);
                c = lerp3(c, accent, 0.8 * edge);
            }
            if stripes && ((v * 18.0).fract() < 0.12) {
                c = lerp3(c, [1.0, 1.0, 1.0], 0.08);
            }
            pixels.extend_from_slice(&[
                (c[0] * 255.0) as u8,
                (c[1] * 255.0) as u8,
                (c[2] * 255.0) as u8,
                255,
            ]);
        }
    }
    RgbaImage {
        width: size,
        height: size,
        pixels,
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

impl Backend for MockBackend {
    fn restore_session(&self) -> Fut<Option<SignedIn>> {
        let user = self
            .with_state(|s| (s.logged_in, Vec::new()))
            .then(|| SignedIn {
                user: self.catalog.user.clone(),
                offline: false,
            });
        self.reply(Ok(user))
    }

    fn login_with_arl(&self, arl: String) -> Fut<User> {
        let arl = arl.trim();
        if arl.len() < 16 || !arl.chars().all(|c| c.is_ascii_alphanumeric()) {
            return self.reply(Err(self.msg(
                "Cet ARL n'est pas valide : copiez le cookie « arl » de deezer.com.",
                "This ARL is not valid: copy the “arl” cookie from deezer.com.",
            )));
        }
        self.with_state(|s| {
            s.logged_in = true;
            ((), Vec::new())
        });
        self.reply(Ok(self.catalog.user.clone()))
    }

    fn login_with_browser(&self) -> Fut<Option<User>> {
        self.with_state(|s| {
            s.logged_in = true;
            ((), Vec::new())
        });
        self.reply(Ok(Some(self.catalog.user.clone())))
    }

    fn logout(&self) -> Fut<()> {
        self.with_state(|s| {
            s.logged_in = false;
            s.playing = false;
            ((), vec![BackendEvent::Player(PlayerEvent::Playing(false))])
        });
        self.reply(Ok(()))
    }

    fn home(&self) -> Fut<Vec<Section>> {
        self.reply(Ok(self.catalog.sections(false, self.english())))
    }

    fn explore(&self) -> Fut<Vec<Section>> {
        self.reply(Ok(self.catalog.sections(true, self.english())))
    }

    fn page(&self, _target: String) -> Fut<Vec<Section>> {
        let mut sections = self.catalog.sections(false, self.english());
        sections.retain(|s| s.items.len() > 4);
        self.reply(Ok(sections))
    }

    fn search(&self, query: String) -> Fut<SearchResults> {
        let q = query.trim().to_lowercase();
        let c = &self.catalog;
        let mut results = SearchResults::default();
        if !q.is_empty() {
            results.tracks = c
                .tracks()
                .filter(|t| contains(&t.title, &q) || contains(&t.artist_names(), &q))
                .take(30)
                .cloned()
                .collect();
            results.albums = c
                .albums
                .iter()
                .filter(|a| {
                    contains(&a.title, &q) || a.artists.iter().any(|r| contains(&r.name, &q))
                })
                .cloned()
                .collect();
            results.artists = c
                .artists
                .iter()
                .filter(|a| contains(&a.name, &q))
                .cloned()
                .collect();
            results.playlists = c
                .playlists
                .iter()
                .filter(|p| contains(&p.title, &q))
                .cloned()
                .collect();
            results.podcasts = c
                .podcasts
                .iter()
                .filter(|p| contains(&p.title, &q))
                .cloned()
                .collect();
            results.top = results
                .artists
                .first()
                .cloned()
                .map(dz_core::Item::Artist)
                .or_else(|| results.albums.first().cloned().map(dz_core::Item::Album))
                .or_else(|| results.tracks.first().cloned().map(dz_core::Item::Track));
        }
        let latency = self.latency / 2;
        Box::pin(async move {
            tokio::time::sleep(latency).await;
            Ok(results)
        })
    }

    fn album(&self, id: Id) -> Fut<Album> {
        self.find(
            &self.catalog.albums,
            |a| a.id == id,
            ("Album introuvable", "Album not found"),
        )
    }

    fn artist(&self, id: Id) -> Fut<Artist> {
        self.find(
            &self.catalog.artists,
            |a| a.id == id,
            ("Artiste introuvable", "Artist not found"),
        )
    }

    fn playlist(&self, id: Id) -> Fut<Playlist> {
        if self.catalog.user.loved_tracks_playlist == Some(id) {
            let mut loved = self.catalog.playlists[0].clone();
            loved.tracks = self.with_state(|s| (s.favourites.clone(), Vec::new()));
            loved.track_count = loved.tracks.len() as u32;
            return self.reply(Ok(loved));
        }
        let playlists = self.with_state(|s| (s.playlists.clone(), Vec::new()));
        self.find(
            &playlists,
            |p| p.id == id,
            ("Playlist introuvable", "Playlist not found"),
        )
    }

    fn podcast(&self, id: Id) -> Fut<Podcast> {
        self.find(
            &self.catalog.podcasts,
            |p| p.id == id,
            ("Podcast introuvable", "Podcast not found"),
        )
    }

    fn mix(&self, id: String) -> Fut<Vec<Track>> {
        let seed = id.bytes().map(u64::from).sum::<u64>();
        self.reply(Ok(self.catalog.sample(seed, 25)))
    }

    fn lyrics(&self, track_id: Id) -> Fut<Option<Lyrics>> {
        self.reply(Ok(self.catalog.lyrics(track_id)))
    }

    fn picture(&self, picture: Picture, size: u32) -> Fut<RgbaImage> {
        Box::pin(async move { Ok(generate_picture(&picture, size)) })
    }

    fn favourite_tracks(&self) -> Fut<Vec<Track>> {
        self.reply(Ok(self.with_state(|s| (s.favourites.clone(), Vec::new()))))
    }

    fn set_favourite(&self, track: Track, favourite: bool) -> Fut<()> {
        self.with_state(|s| {
            s.favourites.retain(|t| t.id != track.id);
            if favourite {
                s.favourites.insert(0, track);
            }
            ((), Vec::new())
        });
        self.reply(Ok(()))
    }

    fn library_playlists(&self) -> Fut<Vec<Playlist>> {
        self.reply(Ok(self.with_state(|s| (s.playlists.clone(), Vec::new()))))
    }

    fn library_albums(&self) -> Fut<Vec<Album>> {
        self.reply(Ok(self.with_state(|s| (s.albums.clone(), Vec::new()))))
    }

    fn library_artists(&self) -> Fut<Vec<Artist>> {
        self.reply(Ok(self.with_state(|s| (s.artists.clone(), Vec::new()))))
    }

    fn library_podcasts(&self) -> Fut<Vec<Podcast>> {
        self.reply(Ok(self.catalog.podcasts.iter().take(2).cloned().collect()))
    }

    fn history(&self) -> Fut<Vec<Track>> {
        self.reply(Ok(self.with_state(|s| (s.history.clone(), Vec::new()))))
    }

    fn set_saved(&self, item: LibraryItem, saved: bool) -> Fut<()> {
        fn set<T>(list: &mut Vec<T>, item: T, saved: bool, id: impl Fn(&T) -> Id) {
            list.retain(|x| id(x) != id(&item));
            if saved {
                list.insert(0, item);
            }
        }
        self.with_state(|s| {
            match item {
                LibraryItem::Album(a) => set(&mut s.albums, a, saved, |a| a.id),
                LibraryItem::Artist(a) => set(&mut s.artists, a, saved, |a| a.id),
                LibraryItem::Playlist(p) => set(&mut s.playlists, p, saved, |p| p.id),
            }
            ((), Vec::new())
        });
        self.reply(Ok(()))
    }

    fn create_playlist(&self, title: String, tracks: Vec<Track>) -> Fut<Id> {
        let user = &self.catalog.user;
        let creator = UserRef {
            id: user.id,
            name: user.name.clone(),
            picture: user.picture.clone(),
        };
        let id = self.with_state(|s| {
            let id = 1 + s.playlists.iter().map(|p| p.id).max().unwrap_or(3_000);
            let playlist = Playlist {
                id,
                title,
                picture: mock_data::picture("playlist", id),
                creator: Some(creator),
                track_count: tracks.len() as u32,
                tracks,
                ..Playlist::default()
            };
            s.playlists.insert(0, playlist);
            (id, Vec::new())
        });
        self.reply(Ok(id))
    }

    fn rename_playlist(&self, id: Id, title: String) -> Fut<()> {
        self.change_playlist(id, |p| p.title = title)
    }

    fn delete_playlist(&self, id: Id) -> Fut<()> {
        self.with_state(|s| {
            s.playlists.retain(|p| p.id != id);
            ((), Vec::new())
        });
        self.reply(Ok(()))
    }

    fn add_to_playlist(&self, id: Id, tracks: Vec<Track>) -> Fut<()> {
        self.change_playlist(id, |p| p.tracks.extend(tracks))
    }

    fn remove_from_playlist(&self, id: Id, tracks: Vec<Track>) -> Fut<()> {
        self.change_playlist(id, |p| {
            p.tracks.retain(|t| !tracks.iter().any(|r| r.id == t.id));
        })
    }

    fn offline_library(&self) -> Fut<OfflineLibrary> {
        let library = self.with_state(|s| {
            let mut library = OfflineLibrary::default();
            let mut seen = HashSet::new();
            for d in &s.downloads {
                let there = d.split().0.to_vec();
                let new = there.iter().filter(|t| seen.insert(t.id)).cloned();
                library.tracks.extend(new);
                match &d.target {
                    _ if there.is_empty() => {}
                    DownloadTarget::Track(_) => {}
                    DownloadTarget::Album(a) => library.albums.push(Album {
                        tracks: there,
                        ..a.clone()
                    }),
                    DownloadTarget::Playlist(p) => library.playlists.push(Playlist {
                        tracks: there,
                        ..p.clone()
                    }),
                }
            }
            (library, Vec::new())
        });
        self.reply(Ok(library))
    }

    fn player(&self, command: PlayerCommand) -> Fut<()> {
        self.with_state(|s| ((), s.apply(command)));
        Box::pin(async { Ok(()) })
    }

    fn output_devices(&self) -> Fut<Vec<String>> {
        self.reply(Ok(self.catalog.devices.clone()))
    }

    fn download(&self, target: DownloadTarget) -> Fut<()> {
        self.with_state(|s| {
            s.enqueue_download(target);
            ((), vec![s.downloads_event()])
        });
        self.reply(Ok(()))
    }

    fn change_download(&self, key: DownloadKey, action: DownloadAction) -> Fut<()> {
        self.with_state(|s| {
            let found = s.downloads.iter_mut().find(|d| d.item.key == key);
            let mut gone = action == DownloadAction::Remove;
            if let Some(d) = found {
                match action {
                    DownloadAction::Pause => d.item.state = DownloadState::Paused,
                    DownloadAction::Resume | DownloadAction::Sync => {
                        d.item.state = DownloadState::Queued;
                    }
                    DownloadAction::Cancel => {
                        d.item.state = DownloadState::Partial;
                        gone = d.item.tracks_done == 0;
                    }
                    DownloadAction::Remove => {}
                }
            }
            if gone {
                s.downloads.retain(|d| d.item.key != key);
            }
            ((), vec![s.downloads_event()])
        });
        self.reply(Ok(()))
    }

    fn pause_downloads(&self, paused: bool) -> Fut<()> {
        self.with_state(|s| {
            s.downloads_paused = paused;
            ((), vec![s.downloads_event()])
        });
        self.reply(Ok(()))
    }

    fn clear_offline_library(&self) -> Fut<()> {
        self.with_state(|s| {
            s.downloads.clear();
            ((), vec![s.downloads_event()])
        });
        self.reply(Ok(()))
    }

    fn move_offline_library(&self, _folder: Option<PathBuf>) -> Fut<()> {
        self.reply(Ok(()))
    }

    fn check_update(&self, channel: UpdateChannel) -> Fut<UpdateStatus> {
        let status = match channel {
            UpdateChannel::Stable => UpdateStatus::UpToDate,
            UpdateChannel::Beta => UpdateStatus::Available {
                version: "0.2.0-beta.1".into(),
                notes: if self.english() {
                    "Synced lyrics in the mini-player, faster search.".into()
                } else {
                    "Paroles synchronisées dans le mini-lecteur, recherche plus rapide.".into()
                },
            },
        };
        self.set_update(status.clone());
        let latency = self.latency * 4;
        Box::pin(async move {
            tokio::time::sleep(latency).await;
            Ok(status)
        })
    }

    fn download_update(&self) -> Fut<()> {
        let update = self.with_state(|s| (s.update.clone(), Vec::new()));
        if let UpdateStatus::Available { version, .. } = update {
            let progress = 0.0;
            self.set_update(UpdateStatus::Downloading { version, progress });
        }
        self.reply(Ok(()))
    }

    fn install_update(&self) -> Fut<()> {
        self.with_state(|_| ((), vec![BackendEvent::Quit]));
        self.reply(Ok(()))
    }

    fn skip_update(&self) -> Fut<()> {
        self.set_update(UpdateStatus::UpToDate);
        self.reply(Ok(()))
    }

    fn shutdown(&self) {}

    fn apply_settings(&self, settings: Settings) -> Fut<()> {
        self.english.store(
            crate::i18n::Lang::resolve(settings.language) == crate::i18n::Lang::En,
            Ordering::Relaxed,
        );
        self.with_state(|s| {
            s.concurrent = usize::from(settings.downloads.concurrent.max(1));
            s.volume = settings.audio.volume;
            (
                (),
                vec![BackendEvent::Player(PlayerEvent::Volume(s.volume))],
            )
        });
        Box::pin(async { Ok(()) })
    }

    fn events(&self) -> BoxStream<'static, BackendEvent> {
        let rx = self.events.subscribe();
        let state = self.state.clone();
        let initial: VecDeque<BackendEvent> = state
            .lock()
            .map(|s| s.snapshot().into())
            .unwrap_or_default();
        stream::unfold(
            (rx, state, initial, Instant::now()),
            |(mut rx, state, mut buffer, mut last)| async move {
                loop {
                    if let Some(event) = buffer.pop_front() {
                        return Some((event, (rx, state, buffer, last)));
                    }
                    tokio::select! {
                        received = rx.recv() => match received {
                            Ok(event) => buffer.push_back(event),
                            Err(broadcast::error::RecvError::Lagged(_)) => {
                                if let Ok(s) = state.lock() {
                                    buffer.extend(s.snapshot());
                                }
                            }
                            Err(broadcast::error::RecvError::Closed) => return None,
                        },
                        _ = tokio::time::sleep(Duration::from_millis(250)) => {
                            let now = Instant::now();
                            if let Ok(mut s) = state.lock() {
                                buffer.extend(s.tick(now - last));
                            }
                            last = now;
                        }
                    }
                }
            },
        )
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend() -> MockBackend {
        MockBackend::new(Duration::ZERO)
    }

    #[tokio::test]
    async fn catalogue_queries_answer() {
        let b = backend();
        assert!(!b.home().await.unwrap().is_empty());
        let album = &b.catalog.albums[0];
        assert_eq!(b.album(album.id).await.unwrap().id, album.id);
        assert!(b.album(1).await.is_err());
        let results = b.search("lune".into()).await.unwrap();
        assert!(!results.artists.is_empty());
        assert!(b.login_with_arl("short".into()).await.is_err());
        assert!(b.login_with_arl("a".repeat(64)).await.is_ok());
    }

    #[tokio::test]
    async fn player_commands_emit_events() {
        let b = backend();
        let mut events = b.events();
        // The snapshot comes first.
        assert!(matches!(
            events.next().await,
            Some(BackendEvent::Player(PlayerEvent::Queue { .. }))
        ));
        let tracks = b.catalog.albums[1].tracks.clone();
        b.player(PlayerCommand::Play {
            tracks: tracks.clone(),
            start: 2,
            mix: None,
        })
        .await
        .unwrap();
        let mut changed = None;
        while let Some(event) = events.next().await {
            if let BackendEvent::Player(PlayerEvent::TrackChanged(t)) = event {
                if t.as_ref().map(|t| t.id) == Some(tracks[2].id) {
                    changed = t;
                    break;
                }
            }
        }
        assert_eq!(changed.unwrap().id, tracks[2].id);
    }

    #[tokio::test]
    async fn the_queue_can_be_edited() {
        let b = backend();
        let tracks: Vec<Track> = b.catalog.playlists[1].tracks[..5].to_vec();
        for (from, to) in (0..6).flat_map(|from| (0..6).map(move |to| (from, to))) {
            b.player(PlayerCommand::Play {
                tracks: tracks.clone(),
                start: 2,
                mix: None,
            })
            .await
            .unwrap();
            b.player(PlayerCommand::Seek(5_000)).await.unwrap();
            b.player(PlayerCommand::MoveInQueue { from, to })
                .await
                .unwrap();
            let mut expected = tracks.clone();
            if from < 5 && to < 5 {
                let moved = expected.remove(from);
                expected.insert(to, moved);
            }
            let s = b.state.lock().unwrap();
            assert_eq!(s.queue, expected, "{from} -> {to}");
            assert_eq!(s.current(), Some(&tracks[2]), "{from} -> {to}");
            assert!(s.playing && s.position_ms >= 5_000, "it goes on");
        }
        b.player(PlayerCommand::MoveInQueue { from: 2, to: 1 })
            .await
            .unwrap();
        b.player(PlayerCommand::ClearUpcoming).await.unwrap();
        let s = b.state.lock().unwrap();
        assert_eq!(s.queue, [tracks[0].clone(), tracks[2].clone()]);
        assert_eq!((s.index, s.playing), (Some(1), true));
    }

    #[test]
    fn pictures_are_stable() {
        let p = mock_data::picture("cover", 3);
        let a = generate_picture(&p, 32);
        assert_eq!(a, generate_picture(&p, 32));
        assert_eq!(a.pixels.len(), 32 * 32 * 4);
    }
}
