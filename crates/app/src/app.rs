//! Application state, messages and the iced entry point. `update` lives in [`update`], the
//! window layouts in [`crate::ui::shell`] and [`crate::ui::mini`].
mod update;

pub use update::item_picture;

use crate::backend::mock::MockBackend;
use crate::backend::{
    BackendError, BackendEvent, BackendHandle, BackendResult, DownloadItem, DownloadTarget,
    PlayerCommand, RepeatMode, RgbaImage, UpdateStatus,
};
use crate::i18n::{I18n, Lang};
use crate::images::{self, Images};
use crate::pages::search::SearchTab;
use crate::pages::settings::{SettingsMsg, SettingsSection};
use crate::route::{History, Route};
use crate::ui::theme::{self, Pal};
use crate::ui::{mini, shell};
use dz_core::{
    Album, Artist, Id, Lyrics, Playlist, Podcast, SearchResults, Section, Settings, Track, User,
};
use iced::{keyboard, system, theme::Mode, time, window, Color, Size, Subscription, Task, Theme};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type Element<'a> = iced::Element<'a, Message>;

/// Runs DeezRust on the mock backend.
pub fn run() -> iced::Result {
    let settings = Settings::load();
    let backend = BackendHandle::new(MockBackend::default());
    iced::daemon(
        move || App::boot(backend.clone(), settings.clone(), true),
        App::update,
        App::view,
    )
    .title(App::title)
    .theme(App::theme)
    .subscription(App::subscription)
    .scale_factor(App::scale_factor)
    .font(lucide_icons::LUCIDE_FONT_BYTES)
    .default_font(theme::FONT)
    .run()
}

/// Data fetched from the backend.
#[derive(Debug, Clone, PartialEq)]
pub enum Loadable<T> {
    Loading,
    Loaded(T),
    Failed(String),
}

impl<T> Loadable<T> {
    pub fn from_result(result: BackendResult<T>) -> Self {
        match result {
            Ok(value) => Loadable::Loaded(value),
            Err(e) => Loadable::Failed(e.0),
        }
    }

    pub fn get(&self) -> Option<&T> {
        match self {
            Loadable::Loaded(v) => Some(v),
            _ => None,
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Loadable::Loading)
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoginForm {
    pub arl: String,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Session {
    Restoring,
    LoggedOut(LoginForm),
    LoggedIn(User),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Queue,
    Lyrics,
}

/// What the player bar shows, mirrored from backend events.
#[derive(Debug, Clone)]
pub struct Playback {
    pub queue: Vec<Track>,
    pub index: Option<usize>,
    pub track: Option<Track>,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f32,
    /// Volume to restore when unmuting.
    pub muted_from: Option<f32>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// The seek bar while it is being dragged, in ms.
    pub seeking: Option<u64>,
}

impl Playback {
    fn new(volume: f32) -> Self {
        Self {
            queue: Vec::new(),
            index: None,
            track: None,
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            volume,
            muted_from: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            seeking: None,
        }
    }

    /// Position shown by the seek bar.
    pub fn shown_position(&self) -> u64 {
        self.seeking.unwrap_or(self.position_ms)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub query: String,
    pub tab: SearchTab,
    pub generation: u64,
    pub results: Option<Loadable<SearchResults>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub text: String,
    pub born: Instant,
}

/// The user's library pages.
#[derive(Debug, Clone)]
pub struct Library {
    pub favourites: Loadable<Vec<Track>>,
    pub playlists: Loadable<Vec<Playlist>>,
    pub albums: Loadable<Vec<Album>>,
    pub artists: Loadable<Vec<Artist>>,
    pub podcasts: Loadable<Vec<Podcast>>,
    pub offline: Loadable<Vec<Track>>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            favourites: Loadable::Loading,
            playlists: Loadable::Loading,
            albums: Loadable::Loading,
            artists: Loadable::Loading,
            podcasts: Loadable::Loading,
            offline: Loadable::Loading,
        }
    }
}

/// A list of tracks shown somewhere, so a row can say "play this list from here" without
/// carrying the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackSource {
    Album(Id),
    Playlist(Id),
    ArtistTop(Id),
    Favourites,
    Offline,
    Search,
    Queue,
}

/// Something that can be played as a whole from a card or a header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Collection {
    Album(Id),
    Playlist(Id),
    Artist(Id),
    Mix(String),
}

#[derive(Debug, Clone)]
pub enum Loaded {
    Home(BackendResult<Vec<Section>>),
    Explore(BackendResult<Vec<Section>>),
    Album(Id, BackendResult<Album>),
    Artist(Id, BackendResult<Artist>),
    Playlist(Id, BackendResult<Playlist>),
    Podcast(Id, BackendResult<Podcast>),
    Favourites(BackendResult<Vec<Track>>),
    Playlists(BackendResult<Vec<Playlist>>),
    Albums(BackendResult<Vec<Album>>),
    Artists(BackendResult<Vec<Artist>>),
    Podcasts(BackendResult<Vec<Podcast>>),
    Offline(BackendResult<Vec<Track>>),
    Lyrics(Id, BackendResult<Option<Lyrics>>),
    Devices(BackendResult<Vec<String>>),
    Search(u64, BackendResult<SearchResults>),
}

#[derive(Debug, Clone)]
pub enum LoginMsg {
    ArlChanged(String),
    SubmitArl,
    /// "Se connecter avec Deezer": the embedded login window comes in a later task.
    WithDeezer,
    Done(BackendResult<User>),
    Logout,
    LoggedOut(BackendResult<()>),
}

#[derive(Debug, Clone)]
pub enum Message {
    // Windows and system.
    WindowOpened(window::Id),
    WindowClosed(window::Id),
    SystemTheme(Mode),
    Key(keyboard::Event),
    Tick(Instant),
    MiniDrag,
    ToggleMini,

    // Backend.
    Backend(BackendEvent),
    SessionRestored(BackendResult<Option<User>>),
    Login(LoginMsg),
    Loaded(Box<Loaded>),
    Picture(String, BackendResult<Arc<RgbaImage>>),

    // Navigation.
    /// The main area scrolled to this offset.
    Scrolled(f32),
    Navigate(Route),
    Back,
    Forward,

    // Search.
    SearchInput(String),
    SearchFire(u64),
    SearchTab(SearchTab),

    // Playback.
    Player(PlayerCommand),
    PlayFrom(TrackSource, usize),
    PlayCollection(Collection, bool),
    CollectionLoaded(BackendResult<Vec<Track>>, bool),
    SeekDrag(f32),
    SeekRelease,
    Volume(f32),
    ToggleMute,
    CycleRepeat,
    TogglePanel(Panel),

    // Library actions.
    ToggleFavourite(Track),
    FavouriteSaved(Track, bool, BackendResult<()>),
    Download(DownloadTarget),
    CancelDownload(u64),
    CopyLink(String),
    Done(BackendResult<()>),

    // Toasts.
    Toast(ToastKind, String),
    DismissToast(u64),

    /// Scroll a carousel sideways, by id and distance.
    ScrollCarousel(String, f32),

    // Settings.
    Settings(SettingsMsg),
    SettingsSection(SettingsSection),
    AccentInput(String),
    CheckUpdate,
    UpdateChecked(BackendResult<UpdateStatus>),
    PickFolder,
    FolderPicked(Option<PathBuf>),
    /// Ask before clearing the offline library (true), or give up (false).
    ConfirmClearOffline(bool),
    ClearOffline,
    OfflineCleared(BackendResult<()>),
}

pub struct App {
    pub backend: BackendHandle,
    /// Write settings to disk (off in tests).
    pub persist: bool,
    pub settings: Settings,
    /// Changed since the last save, and when.
    pub settings_dirty: Option<Instant>,
    pub accent_input: String,
    pub i18n: I18n,
    pub system_dark: bool,
    pub main_window: Option<window::Id>,
    pub mini_window: Option<window::Id>,
    pub session: Session,
    pub history: History,
    /// The page is scrolled down: the top bar gets a background.
    pub scrolled: bool,
    pub home: Loadable<Vec<Section>>,
    pub explore: Loadable<Vec<Section>>,
    pub albums: HashMap<Id, Loadable<Album>>,
    pub artists: HashMap<Id, Loadable<Artist>>,
    pub playlists: HashMap<Id, Loadable<Playlist>>,
    pub podcasts: HashMap<Id, Loadable<Podcast>>,
    pub library: Library,
    pub favourite_ids: HashSet<Id>,
    pub search: SearchState,
    pub playback: Playback,
    pub panel: Option<Panel>,
    pub lyrics: HashMap<Id, Loadable<Option<Lyrics>>>,
    pub lyric_line: Option<usize>,
    pub downloads: Vec<DownloadItem>,
    pub update_status: UpdateStatus,
    pub devices: Loadable<Vec<String>>,
    pub images: Images,
    pub toasts: Vec<Toast>,
    pub next_toast: u64,
    pub settings_section: SettingsSection,
    /// The "clear the offline library" button was pressed once and waits for a confirmation.
    pub confirm_clear: bool,
    /// Animation clock for skeletons and the now-playing indicator, in seconds.
    pub phase: f32,
    pub last_tick: Option<Instant>,
}

/// What views need besides their data: colours, strings, images and a few flags.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub pal: Pal,
    pub i18n: I18n,
    pub images: &'a Images,
    pub compact: bool,
    pub animations: bool,
    pub phase: f32,
    pub favourites: &'a HashSet<Id>,
    pub current: Option<Id>,
    pub playing: bool,
}

impl<'a> Ctx<'a> {
    pub fn t(&self, key: &'static str) -> &'static str {
        self.i18n.t(key)
    }
}

pub const MAIN_SCROLL: &str = "main-scroll";
pub const LYRICS_SCROLL: &str = "lyrics-scroll";
pub const SEARCH_INPUT: &str = "search-input";

impl App {
    /// A fresh state; `persist` = save settings to disk.
    pub fn new(backend: BackendHandle, settings: Settings, persist: bool) -> Self {
        let volume = settings.audio.volume;
        Self {
            backend,
            persist,
            accent_input: settings.appearance.accent.clone(),
            i18n: I18n::new(Lang::resolve(settings.language)),
            settings,
            settings_dirty: None,
            system_dark: true,
            main_window: None,
            mini_window: None,
            session: Session::Restoring,
            history: History::default(),
            scrolled: false,
            home: Loadable::Loading,
            explore: Loadable::Loading,
            albums: HashMap::new(),
            artists: HashMap::new(),
            playlists: HashMap::new(),
            podcasts: HashMap::new(),
            library: Library::default(),
            favourite_ids: HashSet::new(),
            search: SearchState::default(),
            playback: Playback::new(volume),
            panel: None,
            lyrics: HashMap::new(),
            lyric_line: None,
            downloads: Vec::new(),
            update_status: UpdateStatus::Idle,
            devices: Loadable::Loading,
            images: Images::default(),
            toasts: Vec::new(),
            next_toast: 0,
            settings_section: SettingsSection::Appearance,
            confirm_clear: false,
            phase: 0.0,
            last_tick: None,
        }
    }

    pub fn boot(
        backend: BackendHandle,
        settings: Settings,
        persist: bool,
    ) -> (Self, Task<Message>) {
        let mut app = Self::new(backend, settings, persist);
        let (main, open) = window::open(main_window_settings());
        app.main_window = Some(main);
        let restore = Task::perform(app.backend.restore_session(), Message::SessionRestored);
        let apply = Task::perform(
            app.backend.apply_settings(app.settings.clone()),
            Message::Done,
        );
        let devices = Task::perform(app.backend.output_devices(), |r| {
            Message::Loaded(Box::new(Loaded::Devices(r)))
        });
        let system_theme = system::theme().map(Message::SystemTheme);
        (
            app,
            Task::batch([
                open.map(Message::WindowOpened),
                restore,
                apply,
                devices,
                system_theme,
            ]),
        )
    }

    pub fn title(&self, window: window::Id) -> String {
        if Some(window) == self.mini_window {
            return "DeezRust — mini".into();
        }
        match &self.playback.track {
            Some(t) if self.playback.playing => {
                format!("{} · {} — DeezRust", t.title, t.artist_names())
            }
            _ => "DeezRust".into(),
        }
    }

    pub fn dark(&self) -> bool {
        match self.settings.appearance.theme {
            dz_core::settings::ThemeMode::Dark => true,
            dz_core::settings::ThemeMode::Light => false,
            dz_core::settings::ThemeMode::System => self.system_dark,
        }
    }

    /// The accent: the current cover's colour when the dynamic accent is on and known, the
    /// chosen one otherwise.
    pub fn accent(&self) -> Color {
        if self.settings.appearance.dynamic_accent {
            if let Some(color) = self
                .playback
                .track
                .as_ref()
                .and_then(|t| self.images.color(&t.album.cover))
            {
                return images::accentify(color);
            }
        }
        theme::parse_hex(&self.settings.appearance.accent).unwrap_or(theme::DEFAULT_ACCENT)
    }

    pub fn pal(&self) -> Pal {
        Pal::new(self.dark(), self.accent())
    }

    pub fn ctx(&self) -> Ctx<'_> {
        Ctx {
            pal: self.pal(),
            i18n: self.i18n,
            images: &self.images,
            compact: self.settings.appearance.compact_lists,
            animations: self.settings.appearance.animations,
            phase: self.phase,
            favourites: &self.favourite_ids,
            current: self.playback.track.as_ref().map(|t| t.id),
            playing: self.playback.playing,
        }
    }

    pub fn theme(&self, _window: window::Id) -> Theme {
        self.pal().theme()
    }

    pub fn scale_factor(&self, _window: window::Id) -> f32 {
        self.settings.appearance.scale.clamp(0.5, 3.0)
    }

    pub fn view(&self, window: window::Id) -> Element<'_> {
        if Some(window) == self.mini_window {
            mini::view(self)
        } else {
            shell::view(self)
        }
    }

    /// Something is still loading and should pulse.
    fn animating(&self) -> bool {
        if !self.settings.appearance.animations {
            return false;
        }
        let page_loading = match self.history.current() {
            Route::Home => self.home.is_loading(),
            Route::Explore => self.explore.is_loading(),
            Route::Album(id) => self.albums.get(id).is_none_or(Loadable::is_loading),
            Route::Artist(id) => self.artists.get(id).is_none_or(Loadable::is_loading),
            Route::Playlist(id) => self.playlists.get(id).is_none_or(Loadable::is_loading),
            Route::Podcast(id) => self.podcasts.get(id).is_none_or(Loadable::is_loading),
            Route::Search => self
                .search
                .results
                .as_ref()
                .is_some_and(Loadable::is_loading),
            _ => false,
        };
        page_loading || self.playback.playing
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            Subscription::run_with(self.backend.clone(), |b| b.events()).map(Message::Backend),
            keyboard::listen().map(Message::Key),
            window::close_events().map(Message::WindowClosed),
            system::theme_changes().map(Message::SystemTheme),
        ];
        let tick = if self.animating() {
            Some(Duration::from_millis(80))
        } else if !self.toasts.is_empty() || self.settings_dirty.is_some() {
            Some(Duration::from_millis(400))
        } else {
            None
        };
        if let Some(every) = tick {
            subs.push(time::every(every).map(Message::Tick));
        }
        Subscription::batch(subs)
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.next_toast += 1;
        self.toasts.push(Toast {
            id: self.next_toast,
            kind,
            text: text.into(),
            born: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn error(&mut self, error: BackendError) {
        self.toast(ToastKind::Error, error.0);
    }
}

pub fn main_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(1320.0, 840.0),
        min_size: Some(Size::new(960.0, 620.0)),
        ..window::Settings::default()
    }
}

pub fn mini_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(400.0, 132.0),
        resizable: false,
        decorations: false,
        level: window::Level::AlwaysOnTop,
        position: window::Position::SpecificWith(|window, monitor| {
            iced::Point::new(
                monitor.width - window.width - 24.0,
                monitor.height - window.height - 72.0,
            )
        }),
        ..window::Settings::default()
    }
}

#[cfg(test)]
mod tests;
