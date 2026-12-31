//! The command palette, opened with Ctrl+K (or Ctrl+P) from anywhere: one field to run an
//! action, go to a page, change a setting, open one of the user's playlists or play something
//! found on Deezer, without leaving the keyboard.
//!
//! [`CommandPalette`] is its state, [`entries`] what it offers for the query typed (fuzzy-matched
//! by [`score`]), [`view`] the overlay the shell lays over the window, and
//! [`App::on_command_palette`] how its messages change the app.
use crate::app::{App, Collection, Ctx, Element, FsMsg, Loadable, Message, Panel, RemoteMsg};
use crate::backend::{BackendResult, PlayerCommand, RepeatMode};
use crate::pages::settings::{SettingsMsg, SettingsSection};
use crate::route::Route;
use crate::ui::style;
use crate::ui::theme::{radius, size, space, Pal, SEMIBOLD};
use crate::ui::widgets::cover::art_faded;
use crate::ui::widgets::ellipsize;
use crate::ui::widgets::icons::{icon, Icon};
use dz_core::settings::{Language, ThemePreset};
use dz_core::{Album, Artist, AudioQuality, Picture, Playlist, SearchResults, Track};
use iced::keyboard::{self, key::Named, Key, Modifiers};
use iced::widget::{
    button, column, container, mouse_area, opaque, operation, row, rule, scrollable, space as gap,
    text, text_input, Column,
};
use iced::{
    border, event, window, Alignment, Background, Border, Color, Length, Padding, Subscription,
    Task, Theme,
};
use std::cmp::Reverse;
use std::time::{Duration, Instant};

/// The id of the palette's search field, focused as it opens.
pub const INPUT: &str = "command-palette-input";
/// The id of the list of results.
pub const SCROLL: &str = "command-palette-scroll";
pub const WIDTH: f32 = 640.0;
/// Deezer is asked once the query is this long…
pub const DEEZER_MIN_CHARS: usize = 2;
/// …and has rested this long.
pub const DEBOUNCE: Duration = Duration::from_millis(200);
const OPEN: Duration = Duration::from_millis(150);
const CLOSE: Duration = Duration::from_millis(110);
/// The tallest the list of results gets before it scrolls.
const LIST_HEIGHT: f32 = 404.0;
const LIST_PAD: f32 = space::S;
const ROW: f32 = 46.0;
const HEADER: f32 = 28.0;
/// From the top of the window to the palette.
const TOP: f32 = 96.0;
const RECENT: usize = 5;
const SUGGESTIONS: usize = 5;
/// The most entries a group shows for a query.
const PER_GROUP: usize = 6;
const VOLUME_STEP: f32 = 0.1;
/// The crossfade the quick setting turns on, in seconds.
const CROSSFADE_ON: f32 = 6.0;

#[derive(Debug, Clone)]
pub enum PaletteMsg {
    /// Ctrl+K: opens the palette, or closes it when it is open.
    Toggle,
    /// Esc, or a click outside.
    Close,
    Query(String),
    /// ↑ (−1) or ↓ (+1), round the ends.
    Move(i32),
    /// Tab (`true`) or Shift+Tab: to the first entry of the next or previous group.
    Group(bool),
    /// Enter runs the selected entry; with Shift (`true`) it plays rather than opens.
    Run(bool),
    /// A click on the entry at this index.
    Click(usize),
    /// The list scrolled to this offset.
    Scrolled(f32),
    /// The query of this generation has rested long enough: ask Deezer.
    Fire(u64),
    /// What Deezer found for the query of this generation.
    Found(u64, Box<BackendResult<SearchResults>>),
}

/// The palette, and what it remembers between two openings.
#[derive(Debug, Default)]
pub struct CommandPalette {
    /// While it is on screen (or fading out).
    pub shown: Option<Shown>,
    /// The last commands run, the latest first.
    pub recent: Vec<Command>,
    /// Counts queries: a Deezer answer to an older one is dropped.
    pub generation: u64,
}

#[derive(Debug)]
pub struct Shown {
    pub query: String,
    /// Index in [`entries`].
    pub selected: usize,
    /// How far the list is scrolled.
    pub scroll: f32,
    /// What Deezer found, and for which query.
    pub deezer: Option<(String, Loadable<SearchResults>)>,
    opened: Instant,
    closing: Option<Instant>,
    /// The animation clock.
    now: Instant,
}

impl Shown {
    fn new(now: Instant) -> Self {
        Self {
            query: String::new(),
            selected: 0,
            scroll: 0.0,
            deezer: None,
            opened: now,
            closing: None,
            now,
        }
    }

    /// How much of the palette is there, 0 to 1: it fades and grows in, and back out.
    pub fn progress(&self, animations: bool) -> f32 {
        if !animations {
            return 1.0;
        }
        let along = |since: Instant, duration: Duration| {
            let t = self.now.saturating_duration_since(since).as_secs_f32();
            let t = (t / duration.as_secs_f32()).clamp(0.0, 1.0);
            1.0 - (1.0 - t).powi(3)
        };
        match self.closing {
            Some(since) => 1.0 - along(since, CLOSE),
            None => along(self.opened, OPEN),
        }
    }
}

impl CommandPalette {
    /// On screen and taking keys (not fading out).
    pub fn is_open(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.closing.is_none())
    }

    fn open_mut(&mut self) -> Option<&mut Shown> {
        self.shown.as_mut().filter(|s| s.closing.is_none())
    }

    fn open(&mut self) {
        self.generation += 1;
        self.shown = Some(Shown::new(Instant::now()));
    }

    fn close(&mut self, animations: bool) {
        self.generation += 1;
        match &mut self.shown {
            Some(shown) if animations => {
                let now = Instant::now();
                shown.now = now;
                shown.closing.get_or_insert(now);
            }
            _ => self.shown = None,
        }
    }

    fn remember(&mut self, command: Command) {
        self.recent.retain(|c| *c != command);
        self.recent.insert(0, command);
        self.recent.truncate(RECENT);
    }

    fn animating(&self, animations: bool) -> bool {
        animations
            && self
                .shown
                .as_ref()
                .is_some_and(|s| s.closing.is_some() || s.progress(true) < 1.0)
    }

    /// Moves the animation on; once faded out, the palette goes.
    pub fn tick(&mut self, now: Instant) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        shown.now = now;
        if shown
            .closing
            .is_some_and(|since| now.saturating_duration_since(since) >= CLOSE)
        {
            self.shown = None;
        }
    }

    /// While it is open, the keys its field keeps for itself (Esc) reach it too; while it is
    /// closed, Ctrl+K reaches it even from a field that would keep it; while it moves, a frame
    /// clock.
    pub fn subscriptions(&self, animations: bool) -> Vec<Subscription<Message>> {
        let mut subs = Vec::new();
        if self.is_open() {
            subs.push(event::listen_with(captured_key));
        } else {
            subs.push(event::listen_with(captured_opener));
        }
        if self.animating(animations) {
            subs.push(window::frames().map(Message::Tick));
        }
        subs
    }
}

/// A key a widget kept for itself, as [`Message::Key`]: `keyboard::listen` only reports the
/// others, so together they bring every key to the open palette once.
fn captured_key(event: iced::Event, status: event::Status, _: window::Id) -> Option<Message> {
    match (event, status) {
        (
            iced::Event::Keyboard(key @ keyboard::Event::KeyPressed { .. }),
            event::Status::Captured,
        ) => Some(Message::Key(key)),
        _ => None,
    }
}

/// [`captured_key`] for Ctrl+K and Ctrl+P alone.
fn captured_opener(
    event: iced::Event,
    status: event::Status,
    window: window::Id,
) -> Option<Message> {
    match &event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
            if opens(key, *modifiers) =>
        {
            captured_key(event, status, window)
        }
        _ => None,
    }
}

/// Ctrl+K or Ctrl+P (⌘ on a Mac): opens the palette from anywhere, a text field included.
pub fn opens(key: &Key, modifiers: Modifiers) -> bool {
    modifiers.command()
        && matches!(key.as_ref(), Key::Character(c) if c.eq_ignore_ascii_case("k") || c.eq_ignore_ascii_case("p"))
}

/// What a key does while the palette is open; the others go to its field, or nowhere.
pub fn key(key: &Key, modifiers: Modifiers) -> Option<PaletteMsg> {
    match key.as_ref() {
        Key::Named(Named::Escape) => Some(PaletteMsg::Close),
        Key::Named(Named::ArrowUp) => Some(PaletteMsg::Move(-1)),
        Key::Named(Named::ArrowDown) => Some(PaletteMsg::Move(1)),
        Key::Named(Named::Tab) => Some(PaletteMsg::Group(!modifiers.shift())),
        Key::Named(Named::Enter) => Some(PaletteMsg::Run(modifiers.shift())),
        _ if opens(key, modifiers) => Some(PaletteMsg::Toggle),
        _ => None,
    }
}

/// The player's actions the palette offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    PlayPause,
    Next,
    Previous,
    Shuffle,
    Repeat,
    FullScreen,
    Mini,
    Lyrics,
    Queue,
    Flow,
    VolumeUp,
    VolumeDown,
    Mute,
    /// Controls DeezRust from a phone.
    Phone,
}

impl Act {
    pub const ALL: [Act; 14] = [
        Act::PlayPause,
        Act::Next,
        Act::Previous,
        Act::Shuffle,
        Act::Repeat,
        Act::FullScreen,
        Act::Mini,
        Act::Lyrics,
        Act::Queue,
        Act::Flow,
        Act::VolumeUp,
        Act::VolumeDown,
        Act::Mute,
        Act::Phone,
    ];

    fn message(self, app: &App) -> Message {
        let volume = app.playback.volume;
        match self {
            Act::PlayPause => Message::Player(PlayerCommand::TogglePause),
            Act::Next => Message::Player(PlayerCommand::Next),
            Act::Previous => Message::Player(PlayerCommand::Previous),
            Act::Shuffle => Message::Player(PlayerCommand::SetShuffle(!app.playback.shuffle)),
            Act::Repeat => Message::CycleRepeat,
            Act::FullScreen => Message::FullScreen(FsMsg::Toggle),
            Act::Mini => Message::ToggleMini,
            Act::Lyrics => Message::TogglePanel(Panel::Lyrics),
            Act::Queue => Message::TogglePanel(Panel::Queue),
            Act::Flow => {
                Message::PlayCollection(Collection::Mix(dz_deezer::mix::flow_mix().id), false)
            }
            Act::VolumeUp => Message::Volume((volume + VOLUME_STEP).min(1.0)),
            Act::VolumeDown => Message::Volume((volume - VOLUME_STEP).max(0.0)),
            Act::Mute => Message::ToggleMute,
            Act::Phone => Message::Remote(RemoteMsg::Open),
        }
    }
}

/// Something the palette can do.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Act(Act),
    Go(Route),
    /// A tab of the settings.
    Section(SettingsSection),
    Theme(ThemePreset),
    /// Turns Discord Rich Presence on or off.
    Discord,
    /// Turns the crossfade on or off.
    Crossfade,
    Language(Language),
    DownloadQuality(AudioQuality),
    /// Opens it; plays it with Shift.
    Playlist(Box<Playlist>),
    /// Plays it.
    Track(Box<Track>),
    Album(Box<Album>),
    Artist(Box<Artist>),
}

impl Command {
    /// What running it sends; `play`: Shift was held, play rather than open.
    pub fn messages(&self, app: &App, play: bool) -> Vec<Message> {
        let setting = |msg| vec![Message::Settings(msg)];
        let open_or_play = |route: Route, collection: Collection| {
            vec![if play {
                Message::PlayCollection(collection, false)
            } else {
                Message::Navigate(route)
            }]
        };
        match self {
            Command::Act(act) => vec![act.message(app)],
            Command::Go(route) => vec![Message::Navigate(route.clone())],
            Command::Section(section) => vec![
                Message::Navigate(Route::Settings),
                Message::SettingsSection(*section),
            ],
            Command::Theme(theme) => setting(SettingsMsg::Theme(*theme)),
            Command::Discord => setting(SettingsMsg::DiscordEnabled(!app.settings.discord.enabled)),
            Command::Crossfade => setting(SettingsMsg::Crossfade(
                if app.settings.audio.crossfade_secs > 0.0 {
                    0.0
                } else {
                    CROSSFADE_ON
                },
            )),
            Command::Language(language) => setting(SettingsMsg::Language(*language)),
            Command::DownloadQuality(quality) => setting(SettingsMsg::DownloadQuality(*quality)),
            Command::Playlist(p) => open_or_play(Route::Playlist(p.id), Collection::Playlist(p.id)),
            Command::Album(a) => open_or_play(Route::Album(a.id), Collection::Album(a.id)),
            Command::Artist(a) => open_or_play(Route::Artist(a.id), Collection::Artist(a.id)),
            Command::Track(track) => vec![Message::Player(PlayerCommand::Play {
                tracks: vec![(**track).clone()],
                start: 0,
                mix: None,
            })],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Recent,
    Suggestions,
    Actions,
    Pages,
    Settings,
    Playlists,
    Deezer,
}

impl Group {
    fn title(self, cx: &Ctx<'_>) -> &'static str {
        cx.t(match self {
            Group::Recent => "command.group.recent",
            Group::Suggestions => "command.group.suggestions",
            Group::Actions => "command.group.actions",
            Group::Pages => "command.group.pages",
            Group::Settings => "command.group.settings",
            Group::Playlists => "command.group.playlists",
            Group::Deezer => "command.group.deezer",
        })
    }
}

/// One line of the palette.
#[derive(Debug, Clone)]
pub struct Entry {
    pub group: Group,
    pub command: Command,
    pub label: String,
    /// The secondary text, under the label.
    pub detail: String,
    pub glyph: Icon,
    /// Artwork, shown in place of the glyph.
    pub picture: Option<Picture>,
    /// The keyboard shortcut that does the same, on the right.
    pub shortcut: Option<&'static str>,
}

const PAGES: [(Route, &str, Icon); 12] = [
    (Route::Home, "nav.home", Icon::House),
    (Route::Explore, "nav.explore", Icon::Compass),
    (Route::Search, "nav.search", Icon::Search),
    (Route::Favourites, "nav.favourites", Icon::Heart),
    (Route::Playlists, "nav.playlists", Icon::ListMusic),
    (Route::Albums, "nav.albums", Icon::Disc3),
    (Route::Artists, "nav.artists", Icon::Users),
    (Route::Podcasts, "nav.podcasts", Icon::Podcast),
    (Route::History, "nav.history", Icon::History),
    (Route::Downloaded, "nav.downloaded", Icon::HardDriveDownload),
    (Route::Downloads, "nav.downloads", Icon::Download),
    (Route::Settings, "nav.settings", Icon::Settings),
];

fn theme_name(theme: ThemePreset) -> &'static str {
    match theme {
        ThemePreset::Dark => "settings.theme.dark",
        ThemePreset::Oled => "settings.theme.oled",
        ThemePreset::Light => "settings.theme.light",
        ThemePreset::Rouille => "settings.theme.rouille",
        ThemePreset::Midnight => "settings.theme.midnight",
        ThemePreset::System => "settings.theme.system",
    }
}

fn language_name(language: Language) -> &'static str {
    match language {
        Language::System => "settings.language.system",
        Language::French => "lang.fr",
        Language::English => "lang.en",
    }
}

fn quality_name(quality: AudioQuality) -> &'static str {
    match quality {
        AudioQuality::Mp3_128 => "quality.mp3_128",
        AudioQuality::Mp3_320 => "quality.mp3_320",
        AudioQuality::Flac => "quality.flac",
    }
}

fn names(artists: &[dz_core::ArtistRef]) -> String {
    let names: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
    names.join(", ")
}

/// `command` as a line of `group`, labelled for the app as it is now.
fn entry(app: &App, group: Group, command: Command) -> Entry {
    let cx = app.ctx();
    let i = app.i18n;
    let t = |key| i.t(key).to_owned();
    let current = |yes: bool| {
        if yes {
            t("command.current")
        } else {
            String::new()
        }
    };
    let kind = |key, rest: String| format!("{} · {rest}", i.t(key));
    let mut picture = None;
    let mut shortcut = None;
    let (label, detail, glyph) = match &command {
        Command::Act(act) => {
            let volume = format!("{:.0}", app.playback.volume * 100.0);
            let volume = i.tf("command.volume_level", &[("n", &volume)]);
            let on_off = |on| t(if on { "command.on" } else { "command.off" });
            match act {
                Act::PlayPause => {
                    shortcut = Some(i.t("command.key.space"));
                    let detail = match &app.playback.track {
                        Some(track) => format!("{} · {}", track.title, track.artist_names()),
                        None => t("player.nothing"),
                    };
                    let glyph = if app.playback.playing {
                        Icon::Pause
                    } else {
                        Icon::Play
                    };
                    (t("command.play_pause"), detail, glyph)
                }
                Act::Next => {
                    shortcut = Some("Ctrl+→");
                    (t("command.next"), t("player.next"), Icon::SkipForward)
                }
                Act::Previous => {
                    shortcut = Some("Ctrl+←");
                    (t("command.previous"), t("player.previous"), Icon::SkipBack)
                }
                Act::Shuffle => (
                    t("command.shuffle"),
                    on_off(app.playback.shuffle),
                    Icon::Shuffle,
                ),
                Act::Repeat => {
                    let state = match app.playback.repeat {
                        RepeatMode::Off => "player.repeat_off",
                        RepeatMode::All => "player.repeat_all",
                        RepeatMode::One => "player.repeat_one",
                    };
                    (t("command.repeat"), t(state), Icon::Repeat)
                }
                Act::FullScreen => {
                    shortcut = Some("F11");
                    (
                        t("command.full_screen"),
                        t("command.full_screen_desc"),
                        Icon::Maximize,
                    )
                }
                Act::Mini => (
                    t("command.mini"),
                    on_off(app.mini_window.is_some()),
                    Icon::PictureInPicture2,
                ),
                Act::Lyrics => (
                    t("command.lyrics"),
                    on_off(app.panel == Some(Panel::Lyrics)),
                    Icon::MicVocal,
                ),
                Act::Queue => (
                    t("command.queue"),
                    on_off(app.panel == Some(Panel::Queue)),
                    Icon::ListMusic,
                ),
                Act::Flow => (t("command.flow"), t("command.flow_desc"), Icon::Waves),
                Act::VolumeUp => (t("command.volume_up"), volume, Icon::Volume2),
                Act::VolumeDown => (t("command.volume_down"), volume, Icon::Volume1),
                Act::Mute => {
                    let muted = app.playback.muted_from.is_some();
                    let label = if muted {
                        "command.unmute"
                    } else {
                        "command.mute"
                    };
                    (t(label), volume, Icon::VolumeX)
                }
                Act::Phone => (
                    t("command.phone"),
                    on_off(app.settings.remote.enabled),
                    Icon::Smartphone,
                ),
            }
        }
        Command::Go(route) => {
            let (_, key, glyph) = PAGES.iter().find(|(r, ..)| r == route).cloned().unwrap_or((
                Route::Home,
                "nav.home",
                Icon::House,
            ));
            if *route == Route::Search {
                shortcut = Some("Ctrl+F");
            }
            (t(key), t("command.page"), glyph)
        }
        Command::Section(section) => (
            i.tf("command.settings_tab", &[("section", section.label(&cx))]),
            t("command.page"),
            Icon::SlidersHorizontal,
        ),
        Command::Theme(theme) => (
            i.tf("command.theme", &[("name", i.t(theme_name(*theme)))]),
            current(app.settings.appearance.theme == *theme),
            Icon::Palette,
        ),
        Command::Discord => {
            let label = if app.settings.discord.enabled {
                "command.discord_off"
            } else {
                "command.discord_on"
            };
            (t(label), t("settings.discord"), Icon::MessageCircle)
        }
        Command::Crossfade => {
            let label = if app.settings.audio.crossfade_secs > 0.0 {
                "command.crossfade_off"
            } else {
                "command.crossfade_on"
            };
            (t(label), t("settings.audio"), Icon::Blend)
        }
        Command::Language(language) => (
            i.tf(
                "command.language",
                &[("name", i.t(language_name(*language)))],
            ),
            current(app.settings.language == *language),
            Icon::Languages,
        ),
        Command::DownloadQuality(quality) => (
            i.tf(
                "command.download_quality",
                &[("name", i.t(quality_name(*quality)))],
            ),
            current(app.settings.audio.download_quality == *quality),
            Icon::AudioLines,
        ),
        Command::Playlist(p) => {
            picture = Some(p.picture.clone());
            let count = i.count(p.track_count as usize, "count.tracks_one", "count.tracks");
            (
                p.title.clone(),
                kind("command.kind.playlist", count),
                Icon::ListMusic,
            )
        }
        Command::Track(track) => {
            picture = Some(track.album.cover.clone());
            let detail = kind("command.kind.track", track.artist_names());
            (track.title.clone(), detail, Icon::Music)
        }
        Command::Album(album) => {
            picture = Some(album.cover.clone());
            let detail = kind("command.kind.album", names(&album.artists));
            (album.title.clone(), detail, Icon::Disc3)
        }
        Command::Artist(artist) => {
            picture = Some(artist.picture.clone());
            (
                artist.name.clone(),
                t("command.kind.artist"),
                Icon::UserRound,
            )
        }
    };
    Entry {
        group,
        command,
        label,
        detail,
        glyph,
        picture,
        shortcut,
    }
}

fn actions() -> Vec<Command> {
    Act::ALL.into_iter().map(Command::Act).collect()
}

fn pages() -> Vec<Command> {
    let pages = PAGES.iter().map(|(route, ..)| Command::Go(route.clone()));
    let sections = SettingsSection::ALL.into_iter().map(Command::Section);
    pages.chain(sections).collect()
}

fn quick_settings() -> Vec<Command> {
    let themes = ThemePreset::ALL.into_iter().map(Command::Theme);
    let toggles = [Command::Discord, Command::Crossfade];
    let languages = [Language::System, Language::French, Language::English];
    let qualities = [
        AudioQuality::Mp3_128,
        AudioQuality::Mp3_320,
        AudioQuality::Flac,
    ];
    themes
        .chain(toggles)
        .chain(languages.into_iter().map(Command::Language))
        .chain(qualities.into_iter().map(Command::DownloadQuality))
        .collect()
}

fn playlists(app: &App) -> Vec<Command> {
    let list = app.library.playlists.get().into_iter().flatten();
    list.map(|p| Command::Playlist(Box::new(p.clone())))
        .collect()
}

/// What the palette shows for its query, group after group: the order of [`PaletteMsg::Move`]
/// and of the indices of [`PaletteMsg::Click`].
pub fn entries(app: &App) -> Vec<Entry> {
    let Some(shown) = &app.command_palette.shown else {
        return Vec::new();
    };
    let query = shown.query.trim();
    if query.is_empty() {
        return start_entries(app);
    }
    let mut groups = Vec::new();
    for (group, commands) in [
        (Group::Actions, actions()),
        (Group::Pages, pages()),
        (Group::Settings, quick_settings()),
        (Group::Playlists, playlists(app)),
    ] {
        let mut matched: Vec<(i32, Entry)> = commands
            .into_iter()
            .filter_map(|command| {
                let entry = entry(app, group, command);
                score(query, &entry.label).map(|s| (s, entry))
            })
            .collect();
        matched.sort_by_key(|(s, _)| Reverse(*s));
        matched.truncate(PER_GROUP);
        if let Some(&(best, _)) = matched.first() {
            groups.push((best, matched));
        }
    }
    // The group holding the best match first; equal ones keep their order.
    groups.sort_by_key(|(best, _)| Reverse(*best));
    let mut list: Vec<Entry> = groups
        .into_iter()
        .flat_map(|(_, matched)| matched.into_iter().map(|(_, e)| e))
        .collect();
    list.extend(deezer_entries(app, shown));
    list
}

/// With nothing typed: the last commands, and a few suggestions.
fn start_entries(app: &App) -> Vec<Entry> {
    let recent = &app.command_palette.recent;
    let suggestions = [
        Command::Act(Act::PlayPause),
        Command::Act(Act::Flow),
        Command::Go(Route::Search),
        Command::Act(Act::Queue),
        Command::Act(Act::FullScreen),
        Command::Go(Route::Settings),
    ];
    let suggestions = suggestions
        .into_iter()
        .filter(|c| !recent.contains(c))
        .take(SUGGESTIONS);
    let recent = recent.iter().map(|c| entry(app, Group::Recent, c.clone()));
    recent
        .chain(suggestions.map(|c| entry(app, Group::Suggestions, c)))
        .collect()
}

fn deezer_entries(app: &App, shown: &Shown) -> Vec<Entry> {
    if shown.query.trim().chars().count() < DEEZER_MIN_CHARS {
        return Vec::new();
    }
    let Some((_, Loadable::Loaded(found))) = &shown.deezer else {
        return Vec::new();
    };
    let tracks = found
        .tracks
        .iter()
        .take(4)
        .cloned()
        .map(|t| Command::Track(Box::new(t)));
    let albums = found
        .albums
        .iter()
        .take(2)
        .cloned()
        .map(|a| Command::Album(Box::new(a)));
    let artists = found
        .artists
        .iter()
        .take(2)
        .cloned()
        .map(|a| Command::Artist(Box::new(a)));
    let lists = found
        .playlists
        .iter()
        .take(2)
        .cloned()
        .map(|p| Command::Playlist(Box::new(p)));
    tracks
        .chain(albums)
        .chain(artists)
        .chain(lists)
        .map(|c| entry(app, Group::Deezer, c))
        .collect()
}

/// Lower case, without accents: "Écran" and "ecran" are the same to the palette.
fn fold(s: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            'œ' => {
                out.extend(['o', 'e']);
                continue;
            }
            'æ' => {
                out.extend(['a', 'e']);
                continue;
            }
            other => other,
        };
        out.push(plain);
    }
    out
}

/// How well `query` matches `candidate`, its letters in order but not necessarily together
/// (case and accents aside); `None` when they are not all there, or too scattered. Letters
/// starting a word, and letters following each other, count more; gaps and length count
/// against.
pub fn score(query: &str, candidate: &str) -> Option<i32> {
    let q: Vec<char> = fold(query)
        .into_iter()
        .filter(|c| !c.is_whitespace())
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let c = fold(candidate);
    if q.len() > c.len() {
        return None;
    }
    let starts_word = |j: usize| j == 0 || !c[j - 1].is_alphanumeric();
    let bonus = |j: usize| {
        let mut b = 1;
        if starts_word(j) {
            b += 8;
        }
        if j == 0 {
            b += 4;
        }
        b
    };
    // best[j]: the best score of the letters so far, the last one at `j`.
    const NONE: i32 = i32::MIN / 2;
    let mut best: Vec<i32> = (0..c.len())
        .map(|j| {
            if c[j] == q[0] {
                bonus(j) - (j as i32).min(6)
            } else {
                NONE
            }
        })
        .collect();
    for &letter in &q[1..] {
        let mut next = vec![NONE; c.len()];
        // The best previous score minus its gap, carried along `j`.
        let mut carried = NONE;
        for j in 0..c.len() {
            if j > 0 {
                carried = (carried - 1).max(best[j - 1]);
            }
            if c[j] != letter {
                continue;
            }
            let adjacent = if j > 0 && best[j - 1] > NONE {
                best[j - 1] + bonus(j) + 6
            } else {
                NONE
            };
            let gapped = if carried > NONE {
                // `carried` already lost one point per letter skipped, past the first.
                carried - 2 + bonus(j)
            } else {
                NONE
            };
            next[j] = adjacent.max(gapped);
        }
        best = next;
    }
    // Letters strewn in the middle of words are not a match: "lune" is not in "fondu
    // enchaîné". About three points a letter take starts of words or letters together.
    let wanted = 3 * q.len() as i32;
    let top = best.into_iter().max().filter(|&s| s >= wanted)?;
    let extra = (c.len() - q.len()) as i32;
    Some(top * 4 - extra)
}

impl App {
    pub fn on_command_palette(&mut self, msg: PaletteMsg) -> Task<Message> {
        let animations = self.settings.appearance.animations;
        match msg {
            PaletteMsg::Toggle if self.command_palette.is_open() => {
                self.command_palette.close(animations);
                Task::none()
            }
            PaletteMsg::Toggle => {
                self.command_palette.open();
                Task::batch([
                    operation::focus(INPUT),
                    operation::snap_to(SCROLL, operation::RelativeOffset::START),
                ])
            }
            PaletteMsg::Close => {
                self.command_palette.close(animations);
                Task::none()
            }
            PaletteMsg::Query(query) => {
                self.command_palette.generation += 1;
                let generation = self.command_palette.generation;
                let online = self.online;
                let Some(shown) = self.command_palette.open_mut() else {
                    return Task::none();
                };
                shown.query = query;
                shown.selected = 0;
                shown.scroll = 0.0;
                let top = operation::snap_to(SCROLL, operation::RelativeOffset::START);
                if !online || shown.query.trim().chars().count() < DEEZER_MIN_CHARS {
                    shown.deezer = None;
                    return top;
                }
                let fire = Task::perform(tokio::time::sleep(DEBOUNCE), move |_| {
                    Message::CommandPalette(PaletteMsg::Fire(generation))
                });
                Task::batch([top, fire])
            }
            PaletteMsg::Fire(generation) => {
                if generation != self.command_palette.generation {
                    return Task::none();
                }
                let Some(shown) = self.command_palette.open_mut() else {
                    return Task::none();
                };
                let query = shown.query.trim().to_owned();
                if shown.deezer.is_none() {
                    shown.deezer = Some((query.clone(), Loadable::Loading));
                }
                Task::perform(self.backend.search(query), move |result| {
                    Message::CommandPalette(PaletteMsg::Found(generation, Box::new(result)))
                })
            }
            PaletteMsg::Found(generation, result) => {
                if generation != self.command_palette.generation {
                    return Task::none();
                }
                if let Some(shown) = self.command_palette.open_mut() {
                    let query = shown.query.trim().to_owned();
                    shown.deezer = Some((query, Loadable::from_result(*result)));
                }
                self.clamp_selection();
                Task::none()
            }
            PaletteMsg::Move(step) => {
                let list = entries(self);
                let Some(shown) = self.command_palette.open_mut() else {
                    return Task::none();
                };
                if list.is_empty() {
                    return Task::none();
                }
                let n = list.len() as i64;
                shown.selected = (shown.selected as i64 + i64::from(step)).rem_euclid(n) as usize;
                self.reveal(&list)
            }
            PaletteMsg::Group(forward) => {
                let list = entries(self);
                let Some(shown) = self.command_palette.open_mut() else {
                    return Task::none();
                };
                shown.selected = next_group(&list, shown.selected, forward);
                self.reveal(&list)
            }
            PaletteMsg::Run(play) => {
                let selected = self.command_palette.shown.as_ref().map(|s| s.selected);
                match selected {
                    Some(index) if self.command_palette.is_open() => self.run_entry(index, play),
                    _ => Task::none(),
                }
            }
            PaletteMsg::Click(index) if self.command_palette.is_open() => {
                self.run_entry(index, false)
            }
            PaletteMsg::Click(_) => Task::none(),
            PaletteMsg::Scrolled(y) => {
                if let Some(shown) = &mut self.command_palette.shown {
                    shown.scroll = y;
                }
                Task::none()
            }
        }
    }

    /// Closes the palette and runs its entry at `index`.
    fn run_entry(&mut self, index: usize, play: bool) -> Task<Message> {
        let Some(entry) = entries(self).into_iter().nth(index) else {
            return Task::none();
        };
        let messages = entry.command.messages(self, play);
        self.command_palette
            .close(self.settings.appearance.animations);
        self.command_palette.remember(entry.command);
        let mut tasks = Vec::with_capacity(messages.len());
        for message in messages {
            tasks.push(self.update(message));
        }
        Task::batch(tasks)
    }

    /// Keeps the selection on an entry when the list gets shorter.
    fn clamp_selection(&mut self) {
        let len = entries(self).len();
        if let Some(shown) = self.command_palette.open_mut() {
            shown.selected = shown.selected.min(len.saturating_sub(1));
        }
    }

    /// Scrolls the list so that the selected entry shows, with its group's title when it is
    /// the first of it.
    fn reveal(&self, list: &[Entry]) -> Task<Message> {
        let Some(shown) = &self.command_palette.shown else {
            return Task::none();
        };
        let (top, bottom) = span(list, shown.selected);
        let y = if top < shown.scroll {
            top
        } else if bottom > shown.scroll + LIST_HEIGHT {
            bottom - LIST_HEIGHT
        } else {
            return Task::none();
        };
        let offset = operation::AbsoluteOffset { x: 0.0, y };
        operation::scroll_to(SCROLL, offset)
    }
}

/// Where the entry at `index` lies in the list, from the top of its group's title (when it is
/// the group's first) to its bottom, padding included at the ends.
fn span(list: &[Entry], index: usize) -> (f32, f32) {
    let mut y = LIST_PAD;
    let mut previous = None;
    for (i, entry) in list.iter().enumerate() {
        let first = previous != Some(entry.group);
        let title = if first { HEADER } else { 0.0 };
        if i == index {
            let top = if i == 0 { 0.0 } else { y };
            let bottom = y + title + ROW;
            let bottom = if i + 1 == list.len() {
                bottom + LIST_PAD
            } else {
                bottom
            };
            return (top, bottom);
        }
        y += title + ROW;
        previous = Some(entry.group);
    }
    (0.0, 0.0)
}

/// The first entry of the group after (or before) the one holding `selected`, round the ends.
pub fn next_group(list: &[Entry], selected: usize, forward: bool) -> usize {
    let starts: Vec<usize> = (0..list.len())
        .filter(|&i| i == 0 || list[i].group != list[i - 1].group)
        .collect();
    if starts.is_empty() {
        return 0;
    }
    let current = starts.iter().rposition(|&s| s <= selected).unwrap_or(0);
    let n = starts.len();
    let next = if forward {
        (current + 1) % n
    } else if selected != starts[current] {
        // Shift+Tab inside a group goes to its top first.
        current
    } else {
        (current + n - 1) % n
    };
    starts[next]
}

/// `color` seen through `opacity`.
fn see_through(color: Color, opacity: f32) -> Color {
    Color {
        a: color.a * opacity,
        ..color
    }
}

/// The palette over the dimmed window, while it is open or fading out; a click outside closes
/// it.
pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Option<Element<'a>> {
    let shown = app.command_palette.shown.as_ref()?;
    let t = shown.progress(cx.animations);
    let pal = cx.pal.faded(t);
    let cx = Ctx { pal, ..*cx };

    let field = text_input(cx.t("command.placeholder"), &shown.query)
        .id(INPUT)
        .on_input(|q| Message::CommandPalette(PaletteMsg::Query(q)))
        .padding([space::L, 0.0])
        .size(size::LEAD)
        .style(bare(pal));
    let head = row![
        icon(Icon::Search, 18.0).color(pal.muted),
        field,
        keycap(pal, text(cx.t("command.key.escape")).into()),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .padding([0.0, space::L]);

    let divider = || rule::horizontal(1).style(style::divider(pal));
    let card = container(column![
        head,
        divider(),
        results(app, &cx, shown, t),
        divider(),
        footer(&cx),
    ])
    .width(WIDTH * (0.96 + 0.04 * t))
    .style(move |theme| {
        let mut s = style::menu(pal)(theme);
        s.border.radius = radius::L.into();
        s.shadow.color = see_through(s.shadow.color, t);
        s
    })
    .clip(true);

    let shade = cx.pal.shade;
    let layer = container(opaque(card))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .padding(Padding::default().top(TOP - 12.0 * (1.0 - t)))
        .style(move |_| container::Style {
            background: Some(Background::Color(Color {
                a: 0.55 * t,
                ..shade
            })),
            ..container::Style::default()
        });
    Some(opaque(
        mouse_area(layer).on_press(Message::CommandPalette(PaletteMsg::Close)),
    ))
}

fn results<'a>(app: &'a App, cx: &Ctx<'a>, shown: &'a Shown, t: f32) -> Element<'a> {
    let pal = cx.pal;
    let list = entries(app);
    let mut children: Vec<Element<'a>> = Vec::new();
    let mut previous = None;
    for (index, entry) in list.into_iter().enumerate() {
        if previous != Some(entry.group) {
            children.push(title(cx, entry.group));
            previous = Some(entry.group);
        }
        children.push(entry_row(cx, index, entry, index == shown.selected, t));
    }
    // Deezer is being asked, or could not answer.
    let query = shown.query.trim();
    if app.online && query.chars().count() >= DEEZER_MIN_CHARS && previous != Some(Group::Deezer) {
        let status = match &shown.deezer {
            None | Some((_, Loadable::Loading)) => Some(cx.t("command.searching").to_owned()),
            Some((_, Loadable::Failed(error))) => Some(error.clone()),
            Some((_, Loadable::Loaded(_))) => None,
        };
        if let Some(status) = status {
            children.push(title(cx, Group::Deezer));
            children.push(
                container(text(status).size(size::SMALL).color(pal.muted))
                    .height(ROW)
                    .padding([0.0, space::M])
                    .align_y(Alignment::Center)
                    .into(),
            );
        }
    }
    if children.is_empty() {
        let nothing = cx.i18n.tf("command.nothing", &[("query", query)]);
        return container(text(nothing).size(size::BODY).color(pal.muted))
            .center_x(Length::Fill)
            .padding(space::XL)
            .into();
    }
    let content = Column::with_children(children).padding(LIST_PAD);
    container(
        scrollable(content)
            .id(SCROLL)
            .direction(style::slim())
            .style(style::scroll(pal))
            .on_scroll(|v| Message::CommandPalette(PaletteMsg::Scrolled(v.absolute_offset().y))),
    )
    .max_height(LIST_HEIGHT)
    .into()
}

fn title<'a>(cx: &Ctx<'a>, group: Group) -> Element<'a> {
    container(
        text(group.title(cx))
            .size(size::TINY + 0.5)
            .font(SEMIBOLD)
            .color(cx.pal.faint),
    )
    .height(HEADER)
    .padding([0.0, space::M])
    .align_y(Alignment::End)
    .into()
}

fn entry_row<'a>(cx: &Ctx<'a>, index: usize, entry: Entry, selected: bool, t: f32) -> Element<'a> {
    let pal = cx.pal;
    let lead: Element<'a> = match &entry.picture {
        Some(picture) => art_faded(cx, picture, 30.0, radius::S - 2.0, t),
        None => {
            container(icon(entry.glyph, 16.0).color(if selected { pal.accent } else { pal.muted }))
                .center(30)
                .style(style::filled(pal.card, radius::S))
                .into()
        }
    };
    let mut words = column![text(ellipsize(&entry.label, 64))
        .size(size::BODY)
        .font(SEMIBOLD)
        .wrapping(text::Wrapping::None)];
    if !entry.detail.is_empty() {
        words = words.push(
            text(ellipsize(&entry.detail, 80))
                .size(size::SMALL)
                .color(pal.muted)
                .wrapping(text::Wrapping::None),
        );
    }
    let mut line = row![lead, container(words).width(Length::Fill).clip(true)]
        .spacing(space::M)
        .align_y(Alignment::Center);
    if let Some(keys) = entry.shortcut {
        line = line.push(keycap(pal, text(keys).into()));
    }
    if selected {
        line = line.push(icon(Icon::CornerDownLeft, 14.0).color(pal.muted));
    }
    button(line.height(Length::Fill))
        .width(Length::Fill)
        .height(ROW)
        .padding([0.0, space::M])
        .style(move |_: &Theme, status| {
            let background = if selected {
                Some(see_through(pal.accent, 0.16))
            } else {
                match status {
                    button::Status::Hovered => Some(pal.hover),
                    button::Status::Pressed => Some(pal.pressed),
                    _ => None,
                }
            };
            button::Style {
                background: background.map(Background::Color),
                text_color: pal.text,
                border: border::rounded(radius::S),
                ..button::Style::default()
            }
        })
        .on_press(Message::CommandPalette(PaletteMsg::Click(index)))
        .into()
}

/// The keys to press, drawn as a key.
fn keycap<'a>(pal: Pal, content: Element<'a>) -> Element<'a> {
    container(content)
        .padding([1.0, 6.0])
        .style(move |_| container::Style {
            background: Some(Background::Color(pal.card)),
            border: Border {
                color: pal.border,
                width: 1.0,
                radius: 4.0.into(),
            },
            text_color: Some(pal.muted),
            ..container::Style::default()
        })
        .into()
}

fn small_keycap<'a>(pal: Pal, glyphs: &[Icon], label: Option<&'a str>) -> Element<'a> {
    let mut keys = row![].spacing(2).align_y(Alignment::Center);
    if let Some(label) = label {
        keys = keys.push(text(label).size(size::TINY).font(SEMIBOLD));
    }
    for &glyph in glyphs {
        keys = keys.push(icon(glyph, 11.0));
    }
    keycap(pal, keys.into())
}

/// How to drive the palette from the keyboard.
fn footer<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let hint = |cap: Element<'a>, key: &'static str| -> Element<'a> {
        row![cap, text(cx.t(key)).size(size::SMALL).color(pal.muted)]
            .spacing(space::XS + 2.0)
            .align_y(Alignment::Center)
            .into()
    };
    row![
        hint(
            small_keycap(pal, &[Icon::ArrowUp, Icon::ArrowDown], None),
            "command.hint.move"
        ),
        hint(
            small_keycap(pal, &[Icon::CornerDownLeft], None),
            "command.hint.run"
        ),
        hint(
            small_keycap(pal, &[Icon::ArrowBigUp, Icon::CornerDownLeft], None),
            "command.hint.play"
        ),
        hint(small_keycap(pal, &[], Some("Tab")), "command.hint.group"),
        gap().width(Length::Fill),
        small_keycap(pal, &[], Some("Ctrl+K")),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center)
    .padding([space::S + 2.0, space::L])
    .into()
}

/// The palette's field: no box of its own, the card is its box.
fn bare(p: Pal) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, _| text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: p.muted,
        placeholder: p.faint,
        value: p.text,
        selection: see_through(p.accent, 0.4),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_and_case_do_not_matter() {
        assert!(score("ecran", "Plein écran").is_some());
        assert!(score("PLEIN", "plein écran").is_some());
        assert!(score("coeur", "Coups de cœur").is_some());
        assert_eq!(score("xyz", "Accueil"), None);
        assert_eq!(score("", "Accueil"), Some(0));
        // Scattered through the middle of words: no.
        assert_eq!(score("lune", "Activer le fondu enchaîné"), None);
        assert_eq!(score("lune", "Chill du dimanche"), None);
        // A letter alone finds the starts of words only.
        assert!(score("a", "Albums").is_some());
        assert_eq!(score("u", "Albums"), None);
        // Initials and letters together still do.
        assert!(score("rgl", "Réglages").is_some());
        assert!(score("themeoled", "Thème : OLED").is_some());
    }

    #[test]
    fn starts_of_words_and_runs_rank_first() {
        let rank = |query: &str, candidates: &[&'static str]| {
            let mut scored: Vec<_> = candidates
                .iter()
                .filter_map(|c| score(query, c).map(|s| (s, *c)))
                .collect();
            scored.sort_by_key(|(s, _)| Reverse(*s));
            scored.into_iter().map(|(_, c)| c).collect::<Vec<_>>()
        };
        // A prefix beats the same letters further in.
        assert_eq!(
            rank("pa", &["Lecture/Pause", "Paroles"]),
            ["Paroles", "Lecture/Pause"]
        );
        // Letters together beat letters scattered.
        assert_eq!(
            rank(
                "suiv",
                &[
                    "Lecture aléatoire suivie",
                    "Suivant",
                    "Sauvegarde individuelle"
                ]
            )[0],
            "Suivant"
        );
        // Initials find words.
        assert_eq!(
            rank("cdc", &["Coups de cœur", "Couper le son", "Accueil"]),
            ["Coups de cœur"]
        );
        // The shorter label wins a tie.
        assert_eq!(rank("album", &["Albums", "Albums favoris"])[0], "Albums");
    }

    #[test]
    fn tab_goes_from_group_to_group() {
        let e = |group| Entry {
            group,
            command: Command::Discord,
            label: String::new(),
            detail: String::new(),
            glyph: Icon::Play,
            picture: None,
            shortcut: None,
        };
        let list = [
            e(Group::Actions),
            e(Group::Actions),
            e(Group::Pages),
            e(Group::Settings),
            e(Group::Settings),
        ];
        assert_eq!(next_group(&list, 0, true), 2);
        assert_eq!(next_group(&list, 1, true), 2);
        assert_eq!(next_group(&list, 4, true), 0);
        assert_eq!(next_group(&list, 4, false), 3);
        assert_eq!(next_group(&list, 3, false), 2);
        assert_eq!(next_group(&list, 0, false), 3);
        assert_eq!(next_group(&[], 0, true), 0);
    }

    #[test]
    fn keys() {
        let none = Modifiers::empty();
        let k = Key::Character("k".into());
        assert!(opens(&k, Modifiers::CTRL));
        assert!(opens(&Key::Character("p".into()), Modifiers::CTRL));
        assert!(!opens(&k, none));
        let named = |n| Key::Named(n);
        assert!(matches!(
            key(&named(Named::Escape), none),
            Some(PaletteMsg::Close)
        ));
        assert!(matches!(
            key(&named(Named::ArrowUp), none),
            Some(PaletteMsg::Move(-1))
        ));
        assert!(matches!(
            key(&named(Named::Enter), Modifiers::SHIFT),
            Some(PaletteMsg::Run(true))
        ));
        assert!(matches!(
            key(&named(Named::Tab), Modifiers::SHIFT),
            Some(PaletteMsg::Group(false))
        ));
        assert!(matches!(key(&k, Modifiers::CTRL), Some(PaletteMsg::Toggle)));
        assert!(key(&Key::Character("a".into()), none).is_none());
    }
}
