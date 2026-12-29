//! Captures of the real app with real Deezer content, for the website and its trailer:
//!
//! ```text
//! cargo run -p deezrust --release --example showcase -- <out_dir> [--only home,album] [--no-seq]
//! ```
//!
//! It opens the session saved on this machine (the app's own session file; the ARL is never
//! read here), loads real pages, waits for their data and pictures, and draws each screen
//! offscreen with the headless renderer of the snapshot tests: 1280×720 at scale 2 (2560×1440),
//! and the main screens also 1920×1080 at scale 1. Then `captures.json` lists what was written.
//!
//! Nothing happens to the account: the player only shows what it is told (no sound, no listen
//! logged), nothing is downloaded, saved or changed. The account's name and avatar are replaced
//! by "Alex" and the generic avatar, and the sidebar lists public playlists instead of the
//! user's. Pictures, and an empty offline library, are kept in a folder of the system's temp.
//!
//! The crate is a binary only: the app's modules are compiled in here again from `src/`.
#![allow(dead_code, unused_imports)]

#[path = "../src"]
mod src {
    pub mod app;
    pub mod backdrop;
    pub mod backend;
    pub mod desktop;
    pub mod i18n;
    pub mod images;
    pub mod instance;
    pub mod login_window;
    pub mod metered;
    pub mod pages;
    pub mod route;
    pub mod stats;
    pub mod ui;
    #[cfg(not(windows))]
    pub mod wayland;
}
#[cfg(not(windows))]
use src::wayland;
use src::{
    app, backdrop, backend, desktop, i18n, images, instance, login_window, metered, pages, route,
    stats, ui,
};

use anyhow::{bail, Context as _};
use app::{App, FsMsg, FsView, Loadable, Message, Session, MAIN_SCROLL};
use backend::deezer::DeezerBackend;
use backend::{
    Backend, BackendError, BackendEvent, BackendHandle, BackendResult, DownloadAction,
    DownloadItem, DownloadKey, DownloadState, DownloadTarget, Downloads, Fut, LibraryItem,
    OfflineLibrary, PlayerCommand, PlayerEvent, RgbaImage, SignedIn, UpdateStatus,
};
use dz_core::settings::{Language, ThemePreset, UpdateChannel};
use dz_core::{
    Album, Artist, Id, Item, Lyrics, Picture, Playlist, Podcast, SearchResults, Section, Settings,
    Track, User,
};
use iced::advanced::renderer::Headless;
use iced::advanced::widget::operation::scrollable::{scroll_to, AbsoluteOffset};
use iced::futures::stream::BoxStream;
use iced::futures::StreamExt;
use iced::theme::Base;
use iced::{window, Size, Task};
use iced_test::runtime::user_interface::{self, Cache};
use iced_test::runtime::{task, Action, UserInterface};
use pages::settings::{EqPreset, SettingsMsg, SettingsSection};
use route::{History, Route};
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ---- the backend ----------------------------------------------------------------------------

/// The real Deezer backend for what is read; every call that would play, change the account,
/// download or update is refused or does nothing. Pictures come larger than the app asks, for
/// screens at scale 2.
struct Showcase {
    deezer: DeezerBackend,
    /// Pixels of a "full" picture (cards, headers, the full-screen cover).
    full: AtomicU32,
}

const THUMB_PX: u32 = 250;
const PAGE_PX: u32 = 500;
/// Home shows many more cards: they are smaller, and must all fit the memory budget.
const HOME_PX: u32 = 400;
/// The full-screen cover is about 690 px wide at scale 2. Under 2 MiB of RGBA (724 px), the
/// renderer uploads a picture at once; larger ones go to a worker and miss their first frame.
const STAGE_PX: u32 = 720;

fn refused<T: Send + 'static>() -> Fut<T> {
    Box::pin(async { Err(BackendError::new("not in the showcase")) })
}

fn done() -> Fut<()> {
    Box::pin(async { Ok(()) })
}

impl Backend for Showcase {
    fn restore_session(&self) -> Fut<Option<SignedIn>> {
        self.deezer.restore_session()
    }
    fn login_with_arl(&self, _: String) -> Fut<User> {
        refused()
    }
    fn login_with_browser(&self) -> Fut<Option<User>> {
        refused()
    }
    fn logout(&self) -> Fut<()> {
        refused()
    }
    fn home(&self) -> Fut<Vec<Section>> {
        self.deezer.home()
    }
    fn explore(&self) -> Fut<Vec<Section>> {
        self.deezer.explore()
    }
    fn page(&self, target: String) -> Fut<Vec<Section>> {
        self.deezer.page(target)
    }
    fn search(&self, query: String) -> Fut<SearchResults> {
        self.deezer.search(query)
    }
    fn album(&self, id: Id) -> Fut<Album> {
        self.deezer.album(id)
    }
    fn artist(&self, id: Id) -> Fut<Artist> {
        self.deezer.artist(id)
    }
    fn playlist(&self, id: Id) -> Fut<Playlist> {
        self.deezer.playlist(id)
    }
    fn podcast(&self, id: Id) -> Fut<Podcast> {
        self.deezer.podcast(id)
    }
    fn mix(&self, id: String) -> Fut<Vec<Track>> {
        self.deezer.mix(id)
    }
    fn lyrics(&self, track_id: Id) -> Fut<Option<Lyrics>> {
        self.deezer.lyrics(track_id)
    }
    fn picture(&self, picture: Picture, size: u32) -> Fut<RgbaImage> {
        let size = if size <= images::Detail::Thumb.pixels() {
            THUMB_PX
        } else {
            self.full.load(Ordering::Relaxed)
        };
        let md5 = picture.md5.clone();
        let fetch = self.deezer.picture(picture, size);
        Box::pin(async move {
            let result = fetch.await;
            if let Err(e) = &result {
                eprintln!("  ! picture {md5} ({size} px): {e}");
            }
            result
        })
    }
    fn favourite_tracks(&self) -> Fut<Vec<Track>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn set_favourite(&self, _: Track, _: bool) -> Fut<()> {
        refused()
    }
    fn library_playlists(&self) -> Fut<Vec<Playlist>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn library_albums(&self) -> Fut<Vec<Album>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn library_artists(&self) -> Fut<Vec<Artist>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn library_podcasts(&self) -> Fut<Vec<Podcast>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn history(&self) -> Fut<Vec<Track>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn set_saved(&self, _: LibraryItem, _: bool) -> Fut<()> {
        refused()
    }
    fn create_playlist(&self, _: String, _: Vec<Track>) -> Fut<Id> {
        refused()
    }
    fn rename_playlist(&self, _: Id, _: String) -> Fut<()> {
        refused()
    }
    fn delete_playlist(&self, _: Id) -> Fut<()> {
        refused()
    }
    fn add_to_playlist(&self, _: Id, _: Vec<Track>) -> Fut<()> {
        refused()
    }
    fn remove_from_playlist(&self, _: Id, _: Vec<Track>) -> Fut<()> {
        refused()
    }
    fn offline_library(&self) -> Fut<OfflineLibrary> {
        Box::pin(async { Ok(OfflineLibrary::default()) })
    }
    fn player(&self, _: PlayerCommand) -> Fut<()> {
        done()
    }
    fn output_devices(&self) -> Fut<Vec<String>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn download(&self, _: DownloadTarget) -> Fut<()> {
        refused()
    }
    fn change_download(&self, _: DownloadKey, _: DownloadAction) -> Fut<()> {
        refused()
    }
    fn pause_downloads(&self, _: bool) -> Fut<()> {
        refused()
    }
    fn clear_offline_library(&self) -> Fut<()> {
        refused()
    }
    fn move_offline_library(&self, _: Option<PathBuf>) -> Fut<()> {
        refused()
    }
    fn check_update(&self, _: UpdateChannel) -> Fut<UpdateStatus> {
        Box::pin(async { Ok(UpdateStatus::Idle) })
    }
    fn download_update(&self) -> Fut<()> {
        refused()
    }
    fn install_update(&self) -> Fut<()> {
        refused()
    }
    fn skip_update(&self) -> Fut<()> {
        refused()
    }
    fn shutdown(&self) {}
    fn apply_settings(&self, _: Settings) -> Fut<()> {
        done()
    }
    fn events(&self) -> BoxStream<'static, BackendEvent> {
        iced::futures::stream::empty().boxed()
    }
}

// ---- driving the app ------------------------------------------------------------------------

/// Runs a task to its end, feeding its messages back into the app (as the tests do).
async fn settle(app: &mut App, first: Task<Message>) {
    let mut tasks = vec![first];
    while let Some(task) = tasks.pop() {
        let Some(mut stream) = task::into_stream(task) else {
            continue;
        };
        while let Some(action) = stream.next().await {
            if let Action::Output(message) = action {
                tasks.push(app.update(message));
            }
        }
    }
}

async fn send(app: &mut App, message: Message) {
    let task = app.update(message);
    settle(app, task).await;
}

async fn player(app: &mut App, event: PlayerEvent) {
    send(app, Message::Backend(BackendEvent::Player(event))).await;
}

/// The player shows `queue[index]` playing, `position_ms` in.
async fn play(app: &mut App, queue: &[Track], index: usize, position_ms: u64) {
    let track = queue[index].clone();
    let duration_ms = u64::from(track.duration_secs) * 1000;
    player(
        app,
        PlayerEvent::Queue {
            tracks: queue.to_vec(),
            index: Some(index),
        },
    )
    .await;
    player(app, PlayerEvent::TrackChanged(Some(Box::new(track)))).await;
    player(app, PlayerEvent::Playing(true)).await;
    player(
        app,
        PlayerEvent::Position {
            position_ms,
            duration_ms,
        },
    )
    .await;
}

/// Moves the app's clocks well past every animation, the mouse having just moved: the
/// full-screen player is open, its backdrop in, its controls shown.
async fn rest(app: &mut App) {
    let later = Instant::now() + Duration::from_secs(5);
    send(app, Message::Tick(later)).await;
    if let Some(fs) = app.full_screen.as_mut() {
        fs.now = later;
        fs.moved = later;
    }
}

async fn open_page(app: &mut App, route: Route) {
    app.full_screen = None;
    app.search = app::SearchState::default();
    // Each page loads its pictures anew (from the disk cache): no page fills the memory
    // budget of pictures for the next.
    app.images = images::Images::default();
    app.history = History::starting_at(Route::Home);
    if route == Route::Home {
        // As at start: the page signing in opened.
        app.scroll = 0.0;
        if app.home.get().is_none() {
            let home = app.backend.home().await;
            let loaded = app::Loaded::Home(home);
            send(app, Message::Loaded(Box::new(loaded))).await;
        }
    } else {
        send(app, Message::Navigate(route)).await;
    }
}

async fn open_full_screen(app: &mut App, view: FsView, up_next: bool) {
    app.full_screen = None;
    send(app, Message::FullScreen(FsMsg::Open(false))).await;
    send(app, Message::FullScreen(FsMsg::View(view))).await;
    send(app, Message::FullScreen(FsMsg::UpNext(up_next))).await;
    rest(app).await;
    rest(app).await;
}

// ---- drawing --------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Res {
    logical: Size,
    scale: f32,
    suffix: &'static str,
}

const QHD: Res = Res {
    logical: Size::new(1280.0, 720.0),
    scale: 2.0,
    suffix: "",
};
const FHD: Res = Res {
    logical: Size::new(1920.0, 1080.0),
    scale: 1.0,
    suffix: "-1080p",
};
/// How far down Home is scrolled, at 720p and 1080p: past the greeting and Flow.
const HOME_SCROLL: (f32, f32) = (400.0, 400.0);

/// How far down the audio settings are scrolled: the crossfade, then the whole equaliser.
const AUDIO_SCROLL: (f32, f32) = (692.0, 692.0);

const MINI: Res = Res {
    logical: Size::new(400.0, 132.0),
    scale: 2.0,
    suffix: "",
};

impl Res {
    fn physical(self) -> (u32, u32) {
        (
            (self.logical.width * self.scale).round() as u32,
            (self.logical.height * self.scale).round() as u32,
        )
    }
}

struct Studio {
    renderer: iced::Renderer,
    out: PathBuf,
    only: Vec<String>,
    manifest: Vec<serde_json::Value>,
    /// Public playlists for the sidebar: only where there is room for them, at 1080p.
    sidebar: Vec<Playlist>,
    /// How far down the next stills are scrolled, at 720p and at 1080p.
    scroll: (f32, f32),
}

impl Studio {
    fn scroll_for(&self, res: Res) -> Option<f32> {
        let y = if res.logical.height < 800.0 {
            self.scroll.0
        } else {
            self.scroll.1
        };
        (y > 0.0).then_some(y)
    }

    fn wants(&self, name: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|o| name.starts_with(o.as_str()))
    }

    /// Lays the window out `logical` large, scrolled `scroll` down, and lets it see a frame:
    /// returns what it asks for, and its state.
    fn frame(
        &mut self,
        app: &App,
        window: window::Id,
        logical: Size,
        scroll: Option<f32>,
        cache: Cache,
    ) -> (Vec<Message>, Cache) {
        let mut ui = UserInterface::build(app.view(window), logical, cache, &mut self.renderer);
        if let Some(y) = scroll {
            let mut op = scroll_to(
                MAIN_SCROLL.into(),
                AbsoluteOffset {
                    x: None,
                    y: Some(y),
                },
            );
            ui.operate(&self.renderer, &mut op);
        }
        let mut messages = Vec::new();
        let redraw = iced::Event::Window(window::Event::RedrawRequested(Instant::now()));
        let _ = ui.update(
            &[redraw],
            iced::mouse::Cursor::Unavailable,
            &mut self.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        (messages, ui.into_cache())
    }

    /// Loads every picture the window shows (or nearly), as a screen would.
    async fn ready(
        &mut self,
        app: &mut App,
        window: window::Id,
        logical: Size,
        scroll: Option<f32>,
    ) {
        let mut wanted = Vec::new();
        for _ in 0..12 {
            let (messages, _) = self.frame(app, window, logical, scroll, Cache::default());
            wanted = messages
                .into_iter()
                .filter(|m| matches!(m, Message::WantPicture(..)))
                .collect();
            if wanted.is_empty() {
                return;
            }
            let tasks: Vec<_> = wanted.iter().map(|m| app.update(m.clone())).collect();
            settle(app, Task::batch(tasks)).await;
        }
        for message in wanted {
            if let Message::WantPicture(picture, detail) = message {
                let held = app.images.get(&picture, detail).map(|(_, exact)| exact);
                eprintln!(
                    "  ! still asked for: {} {} {detail:?} (in memory: {held:?})",
                    picture.kind, picture.md5
                );
            }
        }
    }

    /// The window drawn, as RGBA.
    fn draw(
        &mut self,
        app: &App,
        window: window::Id,
        res: Res,
        scroll: Option<f32>,
        cache: Cache,
    ) -> (Vec<u8>, Cache) {
        let (_, cache) = self.frame(app, window, res.logical, scroll, cache);
        let mut ui = UserInterface::build(app.view(window), res.logical, cache, &mut self.renderer);
        let theme = app.theme(window);
        let base = theme.base();
        let style = iced::advanced::renderer::Style {
            text_color: base.text_color,
        };
        ui.draw(
            &mut self.renderer,
            &theme,
            &style,
            iced::mouse::Cursor::Unavailable,
        );
        let cache = ui.into_cache();
        let (w, h) = res.physical();
        let rgba = self
            .renderer
            .screenshot(Size::new(w, h), res.scale, base.background_color);
        (rgba, cache)
    }

    fn write(&self, path: &Path, rgba: &[u8], res: Res, fast: bool) -> anyhow::Result<()> {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        use image::ImageEncoder;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let (w, h) = res.physical();
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        let compression = if fast {
            CompressionType::Fast
        } else {
            CompressionType::Best
        };
        PngEncoder::new_with_quality(file, compression, FilterType::Adaptive).write_image(
            rgba,
            w,
            h,
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(())
    }

    /// Draws the main window as `name` in each of `sizes`, once its pictures are in.
    async fn still(
        &mut self,
        app: &mut App,
        name: &str,
        screen: &str,
        content: &str,
        sizes: &[Res],
    ) -> anyhow::Result<()> {
        let window = app.main_window.expect("a main window");
        self.still_of(app, window, name, screen, content, sizes)
            .await
    }

    async fn still_of(
        &mut self,
        app: &mut App,
        window: window::Id,
        name: &str,
        screen: &str,
        content: &str,
        sizes: &[Res],
    ) -> anyhow::Result<()> {
        if !self.wants(name) {
            return Ok(());
        }
        for &res in sizes {
            let sidebar = if res.logical.height < 800.0 {
                Vec::new()
            } else {
                self.sidebar.clone()
            };
            app.library.playlists = Loadable::Loaded(sidebar);
            let scroll = self.scroll_for(res);
            send(app, Message::Scrolled(scroll.unwrap_or(0.0))).await;
            self.ready(app, window, res.logical, scroll).await;
            take_toasts(app);
            let (rgba, _) = self.draw(app, window, res, scroll, Cache::default());
            let file = format!("{name}{}.png", res.suffix);
            self.write(&self.out.join(&file), &rgba, res, false)?;
            self.note(&file, screen, content, res);
            eprintln!("  {file}");
        }
        Ok(())
    }

    fn note(&mut self, file: &str, screen: &str, content: &str, res: Res) {
        let (w, h) = res.physical();
        self.manifest.push(json!({
            "file": file,
            "screen": screen,
            "content": content,
            "width": w,
            "height": h,
            "logical": [res.logical.width, res.logical.height],
            "scale": res.scale,
        }));
    }
}

/// Toasts are not part of a capture: says what they were, for they mean something went wrong.
fn take_toasts(app: &mut App) {
    for toast in app.toasts.drain(..) {
        eprintln!("  ! toast: {}", toast.text);
    }
}

async fn new_renderer() -> anyhow::Result<iced::Renderer> {
    <iced::Renderer as Headless>::new(ui::theme::FONT, 16.into(), None)
        .await
        .context("no headless renderer")
}

// ---- content --------------------------------------------------------------------------------

fn fold(s: &str) -> String {
    s.to_lowercase().replace('’', "'")
}

/// Home sections made of the account's own listening (history, follows, "because you like…"):
/// not shown. What stays is Deezer's editorial content, the most striking first.
fn editorial(sections: &[Section]) -> Vec<Section> {
    const PERSONAL: [&str; 12] = [
        "écouté",
        "pour toi",
        "pour vous",
        "suivi",
        "chez toi",
        "coup de c",
        "redécouvr",
        "parce que",
        "tes ",
        "toi",
        "nostalgique",
        "mixes",
    ];
    const FIRST: [&str; 6] = [
        "noël",
        "best of par genre",
        "sorties de la semaine",
        "playlists 100% féminines",
        "notre top artistes",
        "apaisement",
    ];
    let mut kept: Vec<Section> = sections
        .iter()
        .filter(|s| {
            let title = fold(&s.title);
            title == "flow" || !PERSONAL.iter().any(|p| title.contains(p))
        })
        .cloned()
        .collect();
    let rank = |s: &Section| {
        let title = fold(&s.title);
        if title == "flow" {
            return 0;
        }
        FIRST
            .iter()
            .position(|f| title.starts_with(f))
            .map_or(FIRST.len() + 1, |i| i + 1)
    };
    kept.sort_by_key(rank);
    kept
}

async fn search(b: &BackendHandle, query: &str) -> anyhow::Result<SearchResults> {
    b.search(query.to_owned())
        .await
        .with_context(|| format!("searching {query:?}"))
}

async fn find_album(b: &BackendHandle, query: &str, title: &str) -> anyhow::Result<Album> {
    let results = search(b, query).await?;
    let found = results
        .albums
        .iter()
        .find(|a| fold(&a.title) == fold(title))
        .or_else(|| {
            results
                .albums
                .iter()
                .find(|a| fold(&a.title).contains(&fold(title)))
        })
        .with_context(|| format!("no album {title:?} for {query:?}"))?;
    b.album(found.id)
        .await
        .with_context(|| format!("album {title:?}"))
}

async fn find_artist(b: &BackendHandle, name: &str) -> anyhow::Result<Id> {
    let results = search(b, name).await?;
    results
        .artists
        .iter()
        .find(|a| fold(&a.name) == fold(name))
        .map(|a| a.id)
        .with_context(|| format!("no artist {name:?}"))
}

async fn find_playlist(b: &BackendHandle, query: &str, title: &str) -> anyhow::Result<Playlist> {
    let results = search(b, query).await?;
    let found = results
        .playlists
        .iter()
        .find(|p| fold(&p.title) == fold(title))
        .or_else(|| {
            results
                .playlists
                .iter()
                .find(|p| fold(&p.title).contains(&fold(title)))
        })
        .with_context(|| format!("no playlist {title:?} for {query:?}"))?;
    b.playlist(found.id)
        .await
        .with_context(|| format!("playlist {title:?}"))
}

/// The track of `album` named `title`.
fn track_of(album: &Album, title: &str) -> anyhow::Result<usize> {
    album
        .tracks
        .iter()
        .position(|t| fold(&t.title).starts_with(&fold(title)))
        .with_context(|| format!("no track {title:?} on {:?}", album.title))
}

fn describe(track: &Track) -> String {
    format!(
        "{} — {} (album: {})",
        track.artist_names(),
        track.title,
        track.album.title
    )
}

fn album_item(album: &Album, state: DownloadState, done: u32, progress: f32) -> DownloadItem {
    let total = album.tracks.len() as u32;
    // About 9 MB a track in FLAC.
    let size = u64::from(done) * 9_300_000;
    DownloadItem {
        key: DownloadKey::Album(album.id),
        title: album.title.clone(),
        subtitle: album
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        picture: album.cover.clone(),
        tracks_total: total,
        tracks_done: done,
        progress,
        size_bytes: size,
        state,
    }
}

// ---- the screens ----------------------------------------------------------------------------

struct Args {
    out: PathBuf,
    only: Vec<String>,
    sequences: bool,
}

fn args() -> anyhow::Result<Args> {
    let mut out = None;
    let mut only = Vec::new();
    let mut sequences = true;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--only" => {
                let list = args.next().context("--only needs a list")?;
                only = list.split(',').map(str::to_owned).collect();
            }
            "--no-seq" => sequences = false,
            _ if out.is_none() => out = Some(PathBuf::from(arg)),
            other => bail!("unknown argument {other:?}"),
        }
    }
    let out = out.context("usage: showcase <out_dir> [--only a,b] [--no-seq]")?;
    Ok(Args {
        out,
        only,
        sequences,
    })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Args {
        out,
        only,
        sequences,
    } = args()?;
    std::fs::create_dir_all(&out)?;

    let scratch = std::env::temp_dir().join("deezrust-showcase");
    let mut settings = Settings {
        language: Language::French,
        ..Settings::default()
    };
    settings.appearance.theme = ThemePreset::Dark;
    settings.downloads.folder = Some(scratch.join("offline"));

    let showcase = Arc::new(Showcase {
        deezer: DeezerBackend::showcase(settings.clone(), &scratch)?,
        full: AtomicU32::new(PAGE_PX),
    });
    let backend = BackendHandle(showcase.clone());
    let mut app = App::new(backend.clone(), settings, false);
    app.main_window = Some(window::Id::unique());

    eprintln!("Opening the saved session…");
    let restored = backend.restore_session().await;
    match &restored {
        Ok(Some(signed_in)) if !signed_in.offline => {}
        Ok(Some(_)) => bail!("Deezer cannot be reached"),
        Ok(None) => bail!("no saved session: log in to DeezRust first"),
        Err(e) => bail!("the saved session cannot be opened: {e}"),
    }
    send(&mut app, Message::SessionRestored(restored)).await;
    // Nothing of the account shows: a neutral name, the generic avatar.
    app.session = Session::LoggedIn(User {
        name: "Alex".into(),
        ..User::default()
    });

    let renderer = new_renderer().await?;
    eprintln!("Renderer: {}", renderer.name());
    iced::advanced::graphics::text::font_system()
        .write()
        .expect("the font system")
        .load_font(lucide_icons::LUCIDE_FONT_BYTES.into());
    for font in ui::theme::FONTS {
        iced::advanced::graphics::text::font_system()
            .write()
            .expect("the font system")
            .load_font((*font).into());
    }
    let mut studio = Studio {
        renderer,
        out: out.clone(),
        only,
        manifest: Vec::new(),
        sidebar: Vec::new(),
        scroll: (0.0, 0.0),
    };

    eprintln!("Finding the content…");
    let b = &backend;
    let multitude = find_album(b, "stromae multitude", "Multitude").await?;
    let sante = track_of(&multitude, "Santé")?;
    let nostalgia = find_album(b, "dua lipa future nostalgia", "Future Nostalgia").await?;
    let discovery = find_album(b, "daft punk discovery", "Discovery").await?;
    let nonante = find_album(b, "angele nonante-cinq", "Nonante-Cinq").await?;
    let divide = find_album(b, "ed sheeran divide", "÷").await?;
    let perfect = track_of(&divide, "Perfect")?;
    let angele = find_artist(b, "Angèle").await?;
    // Public playlists in the sidebar, in place of the user's.
    for (query, title) in [
        ("hits du moment", "Hits du moment"),
        ("pop hits", "Pop Hits"),
        ("feel good", "Feel Good"),
        ("chill", "Chill"),
        ("rap francais", "Rap"),
    ] {
        match search(b, query).await {
            Ok(r) => {
                let found = r
                    .playlists
                    .into_iter()
                    .find(|p| fold(&p.title).contains(&fold(title)));
                studio.sidebar.extend(found);
            }
            Err(e) => eprintln!("  ! {e}"),
        }
    }
    app.own_playlists.clear();
    app.favourite_ids.clear();

    // What plays on the pages: Santé, from an album queue.
    let page_queue = multitude.tracks.clone();
    // What plays full screen: Perfect (a bright cover, family-friendly lyrics), then famous
    // tracks.
    let mut stage_queue = vec![divide.tracks[perfect].clone()];
    for (album, title) in [
        (&nostalgia, "Levitating"),
        (&multitude, "Santé"),
        (&discovery, "One More Time"),
        (&nonante, "Libre"),
        (&discovery, "Digital Love"),
        (&nostalgia, "Don't Start Now"),
        (&divide, "Shape of You"),
    ] {
        match track_of(album, title) {
            Ok(i) => stage_queue.push(album.tracks[i].clone()),
            Err(e) => eprintln!("  ! {e}"),
        }
    }

    let sante_text = describe(&multitude.tracks[sante]);
    let stage_text = describe(&stage_queue[0]);

    // Home: Deezer's editorial sections, scrolled to rows of covers (Flow's tile has no
    // artwork: the app shows its logo there).
    eprintln!("Home…");
    play(&mut app, &page_queue, sante, 74_000).await;
    showcase.full.store(HOME_PX, Ordering::Relaxed);
    open_page(&mut app, Route::Home).await;
    let Some(sections) = app.home.get() else {
        bail!("the home page did not load");
    };
    let sections = editorial(sections);
    for s in &sections {
        eprintln!("  section: {} ({} items)", s.title, s.items.len());
    }
    let shown: Vec<String> = sections.iter().map(|s| s.title.clone()).collect();
    app.home = Loadable::Loaded(sections);
    let home_text = format!(
        "Home, Deezer's editorial sections ({}), scrolled past Flow; playing {sante_text}",
        shown.join(", ")
    );
    studio.scroll = HOME_SCROLL;
    studio
        .still(&mut app, "home", "Accueil", &home_text, &[QHD, FHD])
        .await?;
    studio.scroll = (0.0, 0.0);

    // Search.
    eprintln!("Search…");
    showcase.full.store(HOME_PX, Ordering::Relaxed);
    open_page(&mut app, Route::Search).await;
    send(&mut app, Message::SearchInput("daft punk".into())).await;
    studio
        .still(
            &mut app,
            "search",
            "Recherche",
            "Search \"daft punk\"",
            &[QHD, FHD],
        )
        .await?;

    // Album.
    eprintln!("Album…");
    showcase.full.store(PAGE_PX, Ordering::Relaxed);
    open_page(&mut app, Route::Album(multitude.id)).await;
    studio
        .still(
            &mut app,
            "album",
            "Album",
            &format!("Stromae — Multitude; playing {sante_text}"),
            &[QHD, FHD],
        )
        .await?;

    // Artist.
    eprintln!("Artist…");
    open_page(&mut app, Route::Artist(angele)).await;
    studio
        .still(&mut app, "artist", "Artiste", "Angèle", &[QHD, FHD])
        .await?;

    // Playlist.
    eprintln!("Playlist…");
    // Deezer's Disney hits: from Home when it has them, else from a search.
    let on_home = app.home.get().and_then(|sections| {
        sections
            .iter()
            .flat_map(|s| &s.items)
            .find_map(|item| match item {
                Item::Playlist(p) if fold(&p.title).starts_with("les hits disney") => Some(p.id),
                _ => None,
            })
    });
    let playlist = match on_home {
        Some(id) => b.playlist(id).await.context("the Disney hits playlist")?,
        None => find_playlist(b, "les hits disney", "Les Hits Disney").await?,
    };
    open_page(&mut app, Route::Playlist(playlist.id)).await;
    studio
        .still(
            &mut app,
            "playlist",
            "Playlist",
            &format!("Playlist \"{}\"", playlist.title),
            &[QHD, FHD],
        )
        .await?;

    // Downloads.
    eprintln!("Downloads…");
    let items = vec![
        album_item(
            &nostalgia,
            DownloadState::Downloading,
            7,
            7.4 / nostalgia.tracks.len().max(1) as f32,
        ),
        album_item(
            &multitude,
            DownloadState::Done,
            multitude.tracks.len() as u32,
            1.0,
        ),
        album_item(
            &nonante,
            DownloadState::Done,
            nonante.tracks.len() as u32,
            1.0,
        ),
        album_item(
            &discovery,
            DownloadState::Done,
            discovery.tracks.len() as u32,
            1.0,
        ),
        album_item(
            &divide,
            DownloadState::Done,
            divide.tracks.len() as u32,
            1.0,
        ),
    ];
    let offline: HashSet<Id> = [&multitude, &nonante, &discovery, &divide]
        .iter()
        .flat_map(|a| a.tracks.iter().map(|t| t.id))
        .chain(nostalgia.tracks.iter().take(7).map(|t| t.id))
        .collect();
    let pending: HashSet<Id> = nostalgia.tracks.iter().skip(7).map(|t| t.id).collect();
    let used = items.iter().map(|d| d.size_bytes).sum();
    let downloads = Downloads {
        items,
        hold: None,
        used_bytes: used,
        tracks: Arc::new(offline),
        pending: Arc::new(pending),
    };
    send(
        &mut app,
        Message::Backend(BackendEvent::Downloads(downloads)),
    )
    .await;
    showcase.full.store(PAGE_PX, Ordering::Relaxed);
    open_page(&mut app, Route::Downloads).await;
    studio
        .still(
            &mut app,
            "downloads",
            "Téléchargements",
            "Future Nostalgia downloading; Multitude, Nonante-Cinq, Discovery, ÷ done",
            &[QHD],
        )
        .await?;

    // Settings.
    eprintln!("Settings…");
    open_page(&mut app, Route::Settings).await;
    send(
        &mut app,
        Message::SettingsSection(SettingsSection::Appearance),
    )
    .await;
    studio
        .still(
            &mut app,
            "settings-personalisation",
            "Paramètres — Personnalisation",
            "Theme presets",
            &[QHD],
        )
        .await?;
    // Audio: the equaliser on, the "Électronique" preset (bass and treble up), a crossfade.
    send(&mut app, Message::SettingsSection(SettingsSection::Audio)).await;
    for change in [
        SettingsMsg::EqEnabled(true),
        SettingsMsg::EqPreset(EqPreset::Electronic),
        SettingsMsg::Crossfade(4.0),
    ] {
        send(&mut app, Message::Settings(change)).await;
    }
    studio.scroll = AUDIO_SCROLL;
    studio
        .still(
            &mut app,
            "settings-audio",
            "Paramètres — Audio",
            "Equaliser on, preset Électronique (bass and treble up), crossfade 4 s",
            &[QHD],
        )
        .await?;
    studio.scroll = (0.0, 0.0);

    // Every preset, on Home.
    eprintln!("Themes…");
    showcase.full.store(HOME_PX, Ordering::Relaxed);
    open_page(&mut app, Route::Home).await;
    studio.scroll = HOME_SCROLL;
    for (name, preset) in [
        ("sombre", ThemePreset::Dark),
        ("oled", ThemePreset::Oled),
        ("clair", ThemePreset::Light),
        ("rouille", ThemePreset::Rouille),
        ("minuit", ThemePreset::Midnight),
    ] {
        app.settings.appearance.theme = preset;
        studio
            .still(
                &mut app,
                &format!("theme-{name}"),
                &format!("Accueil, thème {name}"),
                &home_text,
                &[QHD],
            )
            .await?;
    }
    app.settings.appearance.theme = ThemePreset::Dark;
    studio.scroll = (0.0, 0.0);

    // Login.
    eprintln!("Login…");
    let signed_in = std::mem::replace(
        &mut app.session,
        Session::LoggedOut(app::LoginForm::default()),
    );
    studio
        .still(&mut app, "login", "Connexion", "Login screen", &[QHD])
        .await?;
    app.session = signed_in;

    // Full screen: larger pictures from here on.
    eprintln!("Full screen…");
    showcase.full.store(STAGE_PX, Ordering::Relaxed);
    app.images = images::Images::default();
    open_page(&mut app, Route::Home).await;
    play(&mut app, &stage_queue, 0, 52_000).await;
    open_full_screen(&mut app, FsView::Cover, false).await;
    studio
        .still(
            &mut app,
            "fullscreen-cover",
            "Lecteur plein écran — pochette",
            &stage_text,
            &[QHD, FHD],
        )
        .await?;

    // Up next.
    open_full_screen(&mut app, FsView::Cover, true).await;
    let up_next: Vec<String> = stage_queue.iter().skip(1).map(describe).collect();
    studio
        .still(
            &mut app,
            "queue",
            "Lecteur plein écran — À suivre",
            &format!("{stage_text}; up next: {}", up_next.join("; ")),
            &[QHD, FHD],
        )
        .await?;

    // Lyrics, four lines in a row.
    open_full_screen(&mut app, FsView::Lyrics, false).await;
    let track_id = stage_queue[0].id;
    let synced = app
        .lyrics
        .get(&track_id)
        .and_then(Loadable::get)
        .and_then(Option::as_ref)
        .map(|l| l.synced.clone())
        .unwrap_or_default();
    if synced.len() < 12 {
        bail!("{stage_text} has no synced lyrics");
    }
    // The chorus' first lines, or else the second quarter of the song.
    let first = synced
        .iter()
        .position(|l| fold(&l.text).contains("dancing in the dark"))
        .map_or(synced.len() / 4, |i| i.saturating_sub(1));
    let first = first.min(synced.len() - 4);
    let duration_ms = u64::from(stage_queue[0].duration_secs) * 1000;
    for k in 0..4 {
        let line = &synced[first + k];
        let position_ms = line.start_ms + 250;
        player(
            &mut app,
            PlayerEvent::Position {
                position_ms,
                duration_ms,
            },
        )
        .await;
        studio
            .still(
                &mut app,
                &format!("fullscreen-lyrics-{}", k + 1),
                "Lecteur plein écran — paroles",
                &format!("{stage_text}; line \"{}\"", line.text),
                &[QHD, FHD],
            )
            .await?;
    }

    // Mini-player.
    eprintln!("Mini-player…");
    app.full_screen = None;
    let mini = window::Id::unique();
    app.mini_window = Some(mini);
    player(
        &mut app,
        PlayerEvent::Position {
            position_ms: 61_000,
            duration_ms,
        },
    )
    .await;
    studio
        .still_of(
            &mut app,
            mini,
            "mini-player",
            "Mini-lecteur",
            &stage_text,
            &[MINI],
        )
        .await?;
    app.mini_window = None;

    if sequences {
        // Lyrics, 3 s at 30 fps, across line changes.
        if studio.wants("lyrics-seq") {
            eprintln!("Lyrics sequence…");
            open_full_screen(&mut app, FsView::Lyrics, false).await;
            let start = synced[first].start_ms.saturating_sub(400);
            let window = app.main_window.expect("a main window");
            studio.ready(&mut app, window, QHD.logical, None).await;
            let mut cache = Cache::default();
            for i in 0..90u64 {
                let position_ms = start + i * 1000 / 30;
                player(
                    &mut app,
                    PlayerEvent::Position {
                        position_ms,
                        duration_ms,
                    },
                )
                .await;
                take_toasts(&mut app);
                let (rgba, next) = studio.draw(&app, window, QHD, None, cache);
                cache = next;
                let file = format!("lyrics-seq/{i:04}.png");
                studio.write(&out.join(&file), &rgba, QHD, true)?;
            }
            studio.note(
                "lyrics-seq/0000.png … 0089.png",
                "Lecteur plein écran — paroles, 90 images à 30 i/s",
                &format!(
                    "{stage_text}; from {:.1} s to {:.1} s",
                    start as f32 / 1000.0,
                    (start + 89 * 1000 / 30) as f32 / 1000.0
                ),
                QHD,
            );
        }

        // Home, scrolled down smoothly: 60 frames.
        if studio.wants("scroll-home") {
            eprintln!("Home scroll…");
            showcase.full.store(HOME_PX, Ordering::Relaxed);
            play(&mut app, &page_queue, sante, 74_000).await;
            open_page(&mut app, Route::Home).await;
            let window = app.main_window.expect("a main window");
            // From where home.png is, past Flow, down through the rows of covers.
            const DISTANCE: f32 = 1100.0;
            let from = HOME_SCROLL.0;
            for y in [0.0, 300.0, 600.0, 900.0, DISTANCE].map(|d| from + d) {
                send(&mut app, Message::Scrolled(y)).await;
                studio.ready(&mut app, window, QHD.logical, Some(y)).await;
            }
            let mut cache = Cache::default();
            for i in 0..60 {
                let t = i as f32 / 59.0;
                // Ease in and out.
                let eased = t * t * (3.0 - 2.0 * t);
                let y = from + (DISTANCE * eased).round();
                send(&mut app, Message::Scrolled(y)).await;
                take_toasts(&mut app);
                let (rgba, next) = studio.draw(&app, window, QHD, Some(y), cache);
                cache = next;
                let file = format!("scroll-home/{i:04}.png");
                studio.write(&out.join(&file), &rgba, QHD, true)?;
            }
            studio.note(
                "scroll-home/0000.png … 0059.png",
                "Accueil, défilement (60 images)",
                &format!(
                    "{home_text}; scrolled {from} to {} logical px, eased",
                    from + DISTANCE
                ),
                QHD,
            );
        }
    }

    // A run with --only keeps what earlier runs wrote of the other screens.
    let path = out.join("captures.json");
    let mut captures = studio.manifest;
    let earlier = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    if let Some(serde_json::Value::Array(old)) = earlier.map(|m| m["captures"].clone()) {
        let new: HashSet<String> = captures
            .iter()
            .filter_map(|c| c["file"].as_str().map(str::to_owned))
            .collect();
        let kept = old
            .into_iter()
            .filter(|c| c["file"].as_str().is_some_and(|f| !new.contains(f)));
        captures.extend(kept);
        captures.sort_by_key(|c| c["file"].as_str().unwrap_or_default().to_owned());
    }
    let manifest = json!({
        "generated_by": "cargo run -p deezrust --release --example showcase",
        "theme": "Sombre unless the screen says otherwise",
        "language": "fr",
        "captures": captures,
    });
    std::fs::write(&path, serde_json::to_string_pretty(&manifest)?)?;
    eprintln!("Done: {}", path.display());
    Ok(())
}
