//! Application state, messages and the iced entry point. `update` lives in [`update`], what
//! concerns the windows, the desktop, the network and updates in [`system`], the window layouts
//! in [`crate::ui::shell`] and [`crate::ui::mini`].
mod now_playing;
pub mod remote;
mod resume;
mod sort;
mod system;
mod update;

pub use now_playing::{FsMsg, FsView, FullScreen, Layer};
pub use remote::RemoteMsg;
pub use sort::{SortList, Sortable};
pub use update::item_picture;

use crate::backdrop::Backdrops;
use crate::backend::{
    BackendError, BackendEvent, BackendHandle, BackendResult, DownloadAction, DownloadKey,
    DownloadTarget, Downloads, ErrorKind, LibraryItem, OfflineLibrary, PlayerCommand, RepeatMode,
    RgbaImage, SignedIn, UpdateStatus,
};
use crate::desktop::Desktop;
use crate::i18n::{I18n, Lang};
use crate::images::{self, Detail, Images};
use crate::instance::Instance;
use crate::pages::search::SearchTab;
use crate::pages::settings::{SettingsMsg, SettingsSection};
use crate::route::{History, Route};
use crate::stats::{Stats, StatsMsg};
use crate::ui::accent::DynamicAccent;
use crate::ui::brand::{self, AppIcon};
use crate::ui::command_palette::{CommandPalette, PaletteMsg};
use crate::ui::dialog::{Dialog, PlaylistMsg};
use crate::ui::palette::{self, Preset};
use crate::ui::theme::{self, Pal};
use crate::ui::{mini, shell};
use dz_core::{
    Album, Artist, Id, Lyrics, Picture, Playlist, Podcast, SearchResults, Section, Settings, Track,
    User,
};
use dz_desktop::DesktopEvent;
use iced::{keyboard, theme::Mode, time, window, Color, Size, Subscription, Task, Theme};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type Element<'a> = iced::Element<'a, Message>;

/// Runs DeezRust until the user quits. `minimized`: starts out of the way, in the notification
/// area when closing goes there too.
pub fn run(
    backend: BackendHandle,
    settings: Settings,
    instance: Instance,
    minimized: bool,
) -> iced::Result {
    let instance = Cell::new(Some(instance));
    iced::daemon(
        move || {
            App::boot(
                backend.clone(),
                settings.clone(),
                instance.take(),
                minimized,
            )
        },
        App::update,
        App::view,
    )
    .title(App::title)
    .theme(App::theme)
    .subscription(App::subscription)
    .scale_factor(App::scale_factor)
    .settings(theme::settings())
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
            Err(e) => Loadable::Failed(e.text),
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

    pub fn is_failed(&self) -> bool {
        matches!(self, Loadable::Failed(_))
    }

    /// Takes the result of a refresh; what is already shown stays when it failed, and the error
    /// comes back to be told otherwise.
    pub fn refresh(&mut self, result: BackendResult<T>) -> Option<BackendError> {
        match (result, &*self) {
            (Err(e), Loadable::Loaded(_)) => Some(e),
            (result, _) => {
                *self = Self::from_result(result);
                None
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoginForm {
    pub arl: String,
    /// The ARL is being tried.
    pub busy: bool,
    /// The Deezer login window is open.
    pub window: bool,
    pub error: Option<String>,
}

impl LoginForm {
    pub fn failed(error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone)]
pub enum Session {
    Restoring,
    /// There is a saved session, but Deezer cannot be reached: says why, and tries again.
    Unreachable(String),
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
    pub history: Loadable<Vec<Track>>,
    pub offline: Loadable<OfflineLibrary>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            favourites: Loadable::Loading,
            playlists: Loadable::Loading,
            albums: Loadable::Loading,
            artists: Loadable::Loading,
            podcasts: Loadable::Loading,
            history: Loadable::Loading,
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
    /// The episodes of a podcast, as tracks.
    Podcast(Id),
    Favourites,
    History,
    Offline,
    Search,
    Queue,
    /// The most played tracks of « Mes stats ».
    Stats,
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
    History(BackendResult<Vec<Track>>),
    Channel(String, BackendResult<Vec<Section>>),
    Offline(BackendResult<OfflineLibrary>),
    Lyrics(Id, BackendResult<Option<Lyrics>>),
    Devices(BackendResult<Vec<String>>),
    Search(u64, BackendResult<SearchResults>),
}

#[derive(Debug, Clone)]
pub enum LoginMsg {
    ArlChanged(String),
    SubmitArl,
    /// "Se connecter avec Deezer": opens the login window.
    WithDeezer,
    /// The login window closed, with an account if the user logged in.
    WindowDone(BackendResult<Option<User>>),
    Done(BackendResult<User>),
    Logout,
    LoggedOut(BackendResult<()>),
}

#[derive(Debug, Clone)]
pub enum Message {
    // Windows and system.
    WindowOpened(window::Id),
    /// The user asks to close a window.
    CloseRequested(window::Id),
    WindowClosed(window::Id),
    /// The native handle of the main window.
    WindowHandle(isize),
    /// The size of the main window, about to be closed to hide it.
    MainSize(Size),
    /// From the tray, the media keys, a shortcut, or DeezRust started again.
    Desktop(DesktopEvent),
    SystemTheme(Mode),
    Key(keyboard::Event),
    Tick(Instant),
    MiniDrag,
    ToggleMini,
    /// The command palette (Ctrl+K).
    CommandPalette(PaletteMsg),
    /// Opens a link in the default browser.
    OpenUrl(String),

    // Backend.
    Backend(BackendEvent),
    SessionRestored(BackendResult<Option<SignedIn>>),
    /// Deezer could not be reached at start: try again.
    RetrySession,
    Login(LoginMsg),
    Loaded(Box<Loaded>),
    /// An artwork came into view.
    WantPicture(Picture, Detail),
    Picture(images::Key, BackendResult<Arc<RgbaImage>>),
    /// The colour of the cover `md5`, for the dynamic accent; `None` when it is grey.
    AccentExtracted(String, Option<Color>),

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
    CollectionLoaded {
        tracks: BackendResult<Vec<Track>>,
        shuffle: bool,
        /// The endless mix they come from.
        mix: Option<String>,
    },
    /// Adds a whole list to the queue.
    EnqueueAll(TrackSource),
    /// Orders a kind of list by this key; the same key again turns the order around.
    Sort(SortList, dz_core::settings::SortKey),
    /// Turns the order of a kind of list around.
    FlipSort(SortList),
    /// What the filter of a track list holds.
    FilterTracks(TrackSource, String),
    SeekDrag(f32),
    SeekRelease,
    Volume(f32),
    ToggleMute,
    CycleRepeat,
    TogglePanel(Panel),
    /// The full-screen player.
    FullScreen(FsMsg),

    // Library actions.
    ToggleFavourite(Track),
    FavouriteSaved(Track, bool, BackendResult<()>),
    /// Adds an album, artist or playlist to the library, or takes it out.
    ToggleSaved(Collection),
    LibrarySaved(Box<LibraryItem>, bool, BackendResult<()>),
    Playlist(PlaylistMsg),
    Download(DownloadTarget),
    DownloadCollection(Collection),
    DownloadQueued(BackendResult<()>),
    ChangeDownload(DownloadKey, DownloadAction),
    /// Pauses every download, or lets them go on.
    PauseDownloads(bool),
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
    /// Where the user wants the offline library; `None` when they gave up choosing.
    FolderPicked(Option<PathBuf>),
    /// The offline library is in this folder now (`None`: the default one).
    LibraryMoved(Option<PathBuf>, BackendResult<()>),
    DownloadUpdate,
    InstallUpdate,
    SkipUpdate,
    /// Not now: the banner goes until the next version or the next start.
    DismissUpdate,
    ShowUpdateNotes,
    /// The licences of what is in the program.
    ShowLicences,
    CloseDialog,
    /// Ask before clearing the offline library (true), or give up (false).
    ConfirmClearOffline(bool),
    ClearOffline,
    OfflineCleared(BackendResult<()>),
    /// Asks before putting the look back as it was at first.
    AskResetLook,
    ResetLook,
    /// Writes the settings to a file the user picks.
    ExportSettings,
    /// Written (true), or the user gave up (false).
    SettingsExported(Result<bool, String>),
    /// Reads settings from a file the user picks.
    ImportSettings,
    /// What the file holds; `None` when the user gave up.
    SettingsFileRead(Option<Result<String, String>>),

    /// The listening statistics and their page.
    Stats(StatsMsg),
    /// DeezRust controlled from a phone.
    Remote(RemoteMsg),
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
    /// What is outside the windows (off in tests).
    pub desktop: Option<Desktop>,
    /// There is a tray icon to bring the main window back with.
    pub tray: bool,
    /// Minimize the main window as it opens.
    pub minimized: bool,
    pub main_window: Option<window::Id>,
    /// The main window is hidden: only the tray shows DeezRust.
    pub main_hidden: bool,
    /// Windows cannot be hidden here (Wayland): the main one is closed, and opened again.
    pub hides_by_closing: bool,
    /// The size the main window had when it was closed to hide it.
    pub main_size: Option<Size>,
    pub mini_window: Option<window::Id>,
    pub session: Session,
    /// The saved session is being tried.
    pub restoring: bool,
    /// Deezer can be reached.
    pub online: bool,
    /// Started without network: the account is only what was kept of it.
    pub account_pending: bool,
    pub history: History,
    /// How far down the page is scrolled.
    pub scroll: f32,
    pub dialog: Option<Dialog>,
    /// The command palette (Ctrl+K), and the commands it remembers.
    pub command_palette: CommandPalette,
    pub home: Loadable<Vec<Section>>,
    pub explore: Loadable<Vec<Section>>,
    pub albums: HashMap<Id, Loadable<Album>>,
    pub artists: HashMap<Id, Loadable<Artist>>,
    pub playlists: HashMap<Id, Loadable<Playlist>>,
    pub podcasts: HashMap<Id, Loadable<Podcast>>,
    pub channels: HashMap<String, Loadable<Vec<Section>>>,
    pub library: Library,
    pub favourite_ids: HashSet<Id>,
    /// The user's own playlists: those that can be changed.
    pub own_playlists: HashSet<Id>,
    pub search: SearchState,
    pub playback: Playback,
    /// The orders of the lists shown, worked out once per change.
    pub shown: sort::Shown,
    /// The filter of a track list, with the list it filters.
    pub track_filter: Option<(TrackSource, String)>,
    pub panel: Option<Panel>,
    /// The full-screen player, while it is open (or closing).
    pub full_screen: Option<FullScreen>,
    /// "Up next" is shown in the full-screen player: remembered while the app runs.
    pub up_next_open: bool,
    /// Blurred covers behind the full-screen player.
    pub backdrops: Backdrops,
    pub lyrics: HashMap<Id, Loadable<Option<Lyrics>>>,
    pub lyric_line: Option<usize>,
    pub downloads: Downloads,
    /// The offline library is moving to another folder.
    pub moving_library: bool,
    pub update_status: UpdateStatus,
    /// How a new version gets installed here.
    pub installation: dz_updater::Installation,
    /// The version whose banner the user closed.
    pub update_dismissed: Option<String>,
    /// The user asked for the download of the update: show how it goes.
    pub update_wanted: bool,
    pub devices: Loadable<Vec<String>>,
    pub images: Images,
    /// The accent taken from the cover playing.
    pub dynamic_accent: DynamicAccent,
    pub toasts: Vec<Toast>,
    pub next_toast: u64,
    pub settings_section: SettingsSection,
    /// The "clear the offline library" button was pressed once and waits for a confirmation.
    pub confirm_clear: bool,
    /// Windows can put a material behind the title bar; `None` until the main window is up.
    pub materials: Option<bool>,
    /// Started minimized or in the tray: nothing starts playing by itself.
    pub quiet_start: bool,
    /// Animation clock for skeletons and the now-playing indicator, in seconds.
    pub phase: f32,
    pub last_tick: Option<Instant>,
    /// The listening statistics: the track followed, and the report « Mes stats » shows.
    pub stats: Stats,
    /// The queue comes from Flow (or one of its moods): its cover drifts while it plays.
    pub flow_queue: bool,
    /// How far Flow's waves have drifted, in seconds (see [`crate::ui::brand::flow_drift`]).
    pub flow_drift: f32,
    /// DeezRust controlled from a phone.
    pub remote: remote::Remote,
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
    /// See [`App::flow_drift`].
    pub flow_drift: f32,
    pub favourites: &'a HashSet<Id>,
    pub own_playlists: &'a HashSet<Id>,
    pub downloads: &'a Downloads,
    /// Deezer can be reached; otherwise only downloads play.
    pub online: bool,
    /// How far down the page is scrolled: long lists only build what is near.
    pub scroll: f32,
    pub current: Option<Id>,
    pub playing: bool,
}

impl<'a> Ctx<'a> {
    pub fn t(&self, key: &'static str) -> &'static str {
        self.i18n.t(key)
    }
}

/// What [`App::page_is`] looks for.
#[derive(Clone, Copy)]
enum Status {
    Loading,
    Failed,
}

const RETRY_SESSION: Duration = Duration::from_secs(5);

pub const MAIN_SCROLL: &str = "main-scroll";
pub const LYRICS_SCROLL: &str = "lyrics-scroll";
pub const SEARCH_INPUT: &str = "search-input";
pub const TRACK_FILTER: &str = "track-filter";

impl App {
    /// A fresh state; `persist` = save settings to disk.
    pub fn new(backend: BackendHandle, settings: Settings, persist: bool) -> Self {
        let volume = settings.audio.volume;
        Self {
            backend,
            persist,
            accent_input: settings.appearance.accent.clone(),
            remote: remote::Remote::new(&settings.remote),
            i18n: I18n::new(Lang::resolve(settings.language)),
            settings,
            settings_dirty: None,
            system_dark: true,
            desktop: None,
            tray: false,
            minimized: false,
            main_window: None,
            main_hidden: false,
            hides_by_closing: false,
            main_size: None,
            mini_window: None,
            session: Session::Restoring,
            restoring: true,
            online: true,
            account_pending: false,
            history: History::default(),
            scroll: 0.0,
            dialog: None,
            command_palette: CommandPalette::default(),
            home: Loadable::Loading,
            explore: Loadable::Loading,
            albums: HashMap::new(),
            artists: HashMap::new(),
            playlists: HashMap::new(),
            podcasts: HashMap::new(),
            channels: HashMap::new(),
            library: Library::default(),
            favourite_ids: HashSet::new(),
            own_playlists: HashSet::new(),
            search: SearchState::default(),
            playback: Playback::new(volume),
            shown: sort::Shown::default(),
            track_filter: None,
            panel: None,
            full_screen: None,
            up_next_open: false,
            backdrops: Backdrops::default(),
            lyrics: HashMap::new(),
            lyric_line: None,
            downloads: Downloads::default(),
            moving_library: false,
            update_status: UpdateStatus::Idle,
            installation: dz_updater::Installation::detect(),
            update_dismissed: None,
            update_wanted: false,
            devices: Loadable::Loading,
            images: Images::default(),
            dynamic_accent: DynamicAccent::default(),
            toasts: Vec::new(),
            next_toast: 0,
            settings_section: SettingsSection::Appearance,
            confirm_clear: false,
            materials: None,
            quiet_start: false,
            phase: 0.0,
            last_tick: None,
            stats: Stats::new(persist),
            flow_queue: false,
            flow_drift: 0.0,
        }
    }

    fn boot(
        backend: BackendHandle,
        settings: Settings,
        instance: Option<Instance>,
        minimized: bool,
    ) -> (Self, Task<Message>) {
        let mut app = Self::new(backend, settings, true);
        let desktop = app.start_desktop(instance);
        app.main_hidden = minimized && app.closes_to_tray();
        app.minimized = minimized && !app.main_hidden;
        app.quiet_start = minimized;
        #[cfg(not(windows))]
        {
            app.hides_by_closing = crate::wayland::in_use();
        }
        let open = if app.main_hidden && app.hides_by_closing {
            Task::none()
        } else {
            app.open_main()
        };
        let restore = Task::perform(app.backend.restore_session(), Message::SessionRestored);
        let apply = Task::perform(
            app.backend.apply_settings(app.settings.clone()),
            Message::Done,
        );
        let devices = Task::perform(app.backend.output_devices(), |r| {
            Message::Loaded(Box::new(Loaded::Devices(r)))
        });
        let system_theme = iced::system::theme().map(Message::SystemTheme);
        let remote = app.apply_remote();
        (
            app,
            Task::batch([open, desktop, restore, apply, devices, system_theme, remote]),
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

    /// The colours of the chosen theme, the system's when it follows Windows.
    pub fn preset(&self) -> &'static Preset {
        palette::preset(self.settings.appearance.theme, self.system_dark)
    }

    /// The accent: the current cover's colour when the dynamic accent is on and known, the
    /// chosen one otherwise.
    pub fn accent(&self) -> Color {
        let chosen = self.chosen_accent();
        if !self.settings.appearance.dynamic_accent {
            return chosen;
        }
        self.dynamic_accent.color(self.preset(), chosen)
    }

    fn chosen_accent(&self) -> Color {
        theme::parse_hex(&self.settings.appearance.accent).unwrap_or(theme::DEFAULT_ACCENT)
    }

    pub fn pal(&self) -> Pal {
        Pal::new(self.preset(), self.accent())
    }

    /// `settings` with the app icon the user chose.
    pub fn with_icon(&self, settings: window::Settings) -> window::Settings {
        window::Settings {
            icon: brand::window_icon(self.settings.appearance.app_icon),
            ..settings
        }
    }

    pub fn ctx(&self) -> Ctx<'_> {
        Ctx {
            pal: self.pal(),
            i18n: self.i18n,
            images: &self.images,
            compact: self.settings.appearance.compact_lists,
            animations: self.settings.appearance.animations,
            phase: self.phase,
            flow_drift: self.flow_drift,
            favourites: &self.favourite_ids,
            own_playlists: &self.own_playlists,
            downloads: &self.downloads,
            online: self.online,
            scroll: self.scroll,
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
        if !self.settings.appearance.animations || self.main_hidden {
            return false;
        }
        self.page_is(Status::Loading) || self.playback.playing
    }

    fn page_is(&self, status: Status) -> bool {
        fn is<T>(data: Option<&Loadable<T>>, status: Status) -> bool {
            match status {
                Status::Loading => data.is_none_or(Loadable::is_loading),
                Status::Failed => data.is_some_and(Loadable::is_failed),
            }
        }
        let library = &self.library;
        match self.history.current() {
            Route::Home => is(Some(&self.home), status),
            Route::Explore => is(Some(&self.explore), status),
            Route::Album(id) => is(self.albums.get(id), status),
            Route::Artist(id) => is(self.artists.get(id), status),
            Route::Playlist(id) => is(self.playlists.get(id), status),
            Route::Podcast(id) => is(self.podcasts.get(id), status),
            Route::Channel { target, .. } => is(self.channels.get(target), status),
            Route::Search => {
                self.search.results.is_some() && is(self.search.results.as_ref(), status)
            }
            Route::Favourites => is(Some(&library.favourites), status),
            Route::Playlists => is(Some(&library.playlists), status),
            Route::Albums => is(Some(&library.albums), status),
            Route::Artists => is(Some(&library.artists), status),
            Route::Podcasts => is(Some(&library.podcasts), status),
            Route::History => is(Some(&library.history), status),
            Route::Downloaded => is(Some(&library.offline), status),
            Route::Downloads | Route::Settings => false,
            Route::Stats => is(Some(&self.stats.report), status),
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            Subscription::run_with(self.backend.clone(), |b| b.events()).map(Message::Backend),
            keyboard::listen().map(Message::Key),
            window::close_requests().map(Message::CloseRequested),
            window::close_events().map(Message::WindowClosed),
            iced::system::theme_changes().map(Message::SystemTheme),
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
        if let Some(fs) = &self.full_screen {
            if fs.animating(self.settings.appearance.animations) {
                subs.push(window::frames().map(Message::Tick));
            } else if fs.waiting() {
                subs.push(time::every(Duration::from_millis(250)).map(Message::Tick));
            }
        }
        subs.extend(
            self.command_palette
                .subscriptions(self.settings.appearance.animations),
        );
        if self.dynamic_accent.fading() {
            subs.push(window::frames().map(Message::Tick));
        }
        if matches!(self.session, Session::Unreachable(_)) {
            subs.push(time::every(RETRY_SESSION).map(|_| Message::RetrySession));
        }
        let pairing = matches!(self.dialog, Some(Dialog::Phone));
        subs.extend(self.remote.subscriptions(pairing));
        Subscription::batch(subs)
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let text = text.into();
        // Several calls often fail for the same reason: say it once.
        self.toasts.retain(|t| t.text != text);
        self.next_toast += 1;
        self.toasts.push(Toast {
            id: self.next_toast,
            kind,
            text,
            born: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn error(&mut self, error: BackendError) {
        // The login screen tells the rest.
        if error.kind != ErrorKind::SignedOut {
            self.toast(ToastKind::Error, error.text);
        }
    }
}

/// On Linux, the name the desktop matches the windows with `deezrust.desktop` by: the application
/// id on Wayland, `WM_CLASS` on X11.
fn platform_settings() -> window::settings::PlatformSpecific {
    window::settings::PlatformSpecific {
        #[cfg(target_os = "linux")]
        application_id: "deezrust".to_owned(),
        ..Default::default()
    }
}

pub fn main_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(1320.0, 840.0),
        min_size: Some(Size::new(960.0, 620.0)),
        // [`Message::CloseRequested`] decides.
        exit_on_close_request: false,
        icon: brand::window_icon(AppIcon::Signature),
        platform_specific: platform_settings(),
        ..window::Settings::default()
    }
}

pub fn mini_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(400.0, 132.0),
        resizable: false,
        decorations: false,
        level: window::Level::AlwaysOnTop,
        platform_specific: platform_settings(),
        icon: brand::window_icon(AppIcon::Signature),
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
