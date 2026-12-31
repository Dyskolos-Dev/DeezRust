//! Drives the whole app on the mock backend: tasks run for real, views are built and drawn by
//! iced's headless renderer.
//!
//! `DEEZRUST_SNAPSHOTS=<dir> cargo test -p deezrust every_page_renders` also writes each screen
//! as a PNG there, to look at the UI without clicking through it; with
//! `DEEZRUST_SNAPSHOTS_ONLY=dark-fr-home,settings` too, only the screens whose name holds one of
//! these (a PNG takes a renderer of its own: the whole set takes long).
mod queue;
mod remote;
mod resume;

use super::*;
use crate::backend::mock::MockBackend;
use crate::backend::{episode_track, DownloadState, PlayerEvent};
use crate::ui::command_palette::{self, Act, Command, Group, PaletteMsg};
use crate::ui::dialog::Dialog;
use dz_core::settings::{
    AppIcon, Appearance, Language, StartPage, ThemePreset, UpdateChannel, WindowBackdrop,
};
use dz_core::AudioQuality;
use iced::advanced::renderer::Headless;
use iced::futures::StreamExt;
use iced_test::runtime::{task, user_interface, Action, UserInterface};
use iced_test::Simulator;

/// Runs a task to its end, feeding its messages back into the app.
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

/// Reads what the backend pushed: the snapshot a new subscriber gets is always up to date.
async fn sync(app: &mut App) {
    let mut events = app.backend.events();
    while let Some(event) = events.next().await {
        let last = matches!(event, BackendEvent::Downloads(_));
        send(app, Message::Backend(event)).await;
        if last {
            return;
        }
    }
}

fn new_app(settings: Settings) -> App {
    let mut app = App::new(
        BackendHandle::new(MockBackend::new(Duration::ZERO)),
        settings,
        false,
    );
    app.main_window = Some(window::Id::unique());
    app
}

async fn logged_in(settings: Settings) -> App {
    let mut app = new_app(settings);
    let restored = app.backend.restore_session().await;
    send(&mut app, Message::SessionRestored(restored)).await;
    let devices = app.backend.output_devices().await;
    send(
        &mut app,
        Message::Loaded(Box::new(Loaded::Devices(devices))),
    )
    .await;
    sync(&mut app).await;
    app
}

/// Draws the window as a screen would, until every picture that comes into view has loaded.
async fn show(app: &mut App) -> usize {
    show_at(app, main_window_settings().size).await
}

/// [`show`], the window `size` large.
async fn show_at(app: &mut App, size: Size) -> usize {
    let mut loaded = 0;
    for _ in 0..4 {
        let mut ui = simulate_at(app, size);
        let frame = window::Event::RedrawRequested(Instant::now());
        ui.simulate([iced::Event::Window(frame)]);
        let wanted: Vec<_> = ui
            .into_messages()
            .filter(|m| matches!(m, Message::WantPicture(..)))
            .collect();
        if wanted.is_empty() {
            return loaded;
        }
        loaded += wanted.len();
        for message in wanted {
            send(app, message).await;
        }
    }
    panic!("pictures keep being asked for");
}

/// Draws screens headlessly. One renderer serves them all: setting one up is slow.
struct Screens {
    renderer: iced::Renderer,
    png_dir: Option<PathBuf>,
    /// Parts of the names of the screens to write; all of them when empty.
    only: Vec<String>,
}

impl Screens {
    async fn new() -> Self {
        Self {
            renderer: <iced::Renderer as Headless>::new(theme::FONT, 16.into(), None)
                .await
                .expect("a headless renderer"),
            png_dir: std::env::var_os("DEEZRUST_SNAPSHOTS").map(PathBuf::from),
            only: std::env::var("DEEZRUST_SNAPSHOTS_ONLY")
                .unwrap_or_default()
                .split(',')
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect(),
        }
    }

    /// The directory to write `name` to, if it is wanted as a PNG.
    fn png_dir(&self, name: &str) -> Option<&PathBuf> {
        let wanted = self.only.is_empty() || self.only.iter().any(|part| name.contains(part));
        self.png_dir.as_ref().filter(|_| wanted)
    }

    fn draw(&mut self, app: &App, name: &str) {
        let window = app.main_window.unwrap();
        self.draw_window(app, name, window, main_window_settings().size);
    }

    fn draw_window(&mut self, app: &App, name: &str, window: window::Id, size: Size) {
        let theme = app.theme(window);
        if let Some(dir) = self.png_dir(name) {
            let settings = theme::settings();
            let mut ui = Simulator::with_size(settings, size, app.view(window));
            let snapshot = ui.snapshot(&theme).expect("the view draws");
            snapshot
                .matches_image(dir.join(name))
                .expect("the PNG is written");
            return;
        }
        let mut ui = UserInterface::build(
            app.view(window),
            size,
            user_interface::Cache::default(),
            &mut self.renderer,
        );
        let style = iced::advanced::renderer::Style {
            text_color: app.pal().text,
        };
        let cursor = iced::mouse::Cursor::Available(iced::Point::new(700.0, 300.0));
        ui.draw(&mut self.renderer, &theme, &style, cursor);
    }
}

fn routes() -> Vec<(&'static str, Route)> {
    vec![
        ("home", Route::Home),
        ("explore", Route::Explore),
        ("search", Route::Search),
        ("favourites", Route::Favourites),
        ("playlists", Route::Playlists),
        ("albums", Route::Albums),
        ("artists", Route::Artists),
        ("podcasts", Route::Podcasts),
        ("history", Route::History),
        ("downloaded", Route::Downloaded),
        ("downloads", Route::Downloads),
        ("settings", Route::Settings),
        ("stats", Route::Stats),
        ("album", Route::Album(2_000)),
        ("artist", Route::Artist(1_000)),
        ("playlist", Route::Playlist(3_001)),
        ("podcast", Route::Podcast(4_000)),
        (
            "channel",
            Route::Channel {
                target: "channels/jazz".into(),
                title: "Jazz".into(),
            },
        ),
    ]
}

/// Every preset with a language; Système is seen light (Windows switches while it runs).
const LOOKS: [(&str, ThemePreset, Language); 6] = [
    ("dark-fr", ThemePreset::Dark, Language::French),
    ("light-en", ThemePreset::Light, Language::English),
    ("oled-fr", ThemePreset::Oled, Language::French),
    ("rouille-en", ThemePreset::Rouille, Language::English),
    ("midnight-fr", ThemePreset::Midnight, Language::French),
    ("system-en", ThemePreset::System, Language::English),
];

#[tokio::test]
async fn every_page_renders() {
    let mut screens = Screens::new().await;
    for (look, theme, language) in LOOKS {
        let mut settings = Settings::default();
        settings.appearance.theme = theme;
        settings.appearance.compact_lists = theme == ThemePreset::Light;
        settings.language = language;

        let mut app = new_app(settings.clone());
        screens.draw(&app, &format!("{look}-restoring"));
        app.session = Session::LoggedOut(LoginForm {
            error: Some("…".into()),
            ..LoginForm::default()
        });
        screens.draw(&app, &format!("{look}-login"));
        app.session = Session::LoggedOut(LoginForm {
            window: true,
            ..LoginForm::default()
        });
        screens.draw(&app, &format!("{look}-login-window"));
        app.session = Session::Unreachable("…".into());
        screens.draw(&app, &format!("{look}-unreachable"));

        let mut app = logged_in(settings).await;
        if theme == ThemePreset::System {
            send(&mut app, Message::SystemTheme(Mode::Light)).await;
            assert!(!app.preset().dark);
        }
        app.history = History::default();
        for (name, route) in routes() {
            // Skeleton first, then the loaded page.
            let load = app.update(Message::Navigate(route.clone()));
            screens.draw(&app, &format!("{look}-{name}-loading"));
            settle(&mut app, load).await;
            assert_eq!(app.history.current(), &route);
            show(&mut app).await;
            screens.draw(&app, &format!("{look}-{name}"));
        }

        send(&mut app, Message::Navigate(Route::Settings)).await;
        for section in SettingsSection::ALL {
            send(&mut app, Message::SettingsSection(section)).await;
            screens.draw(&app, &format!("{look}-settings-{section:?}"));
        }
        // The whole of "Personnalisation", down to "À propos".
        send(
            &mut app,
            Message::SettingsSection(SettingsSection::Appearance),
        )
        .await;
        let window = app.main_window.unwrap();
        let whole = Size::new(main_window_settings().size.width, 2_600.0);
        screens.draw_window(&app, &format!("{look}-settings-whole"), window, whole);

        send(&mut app, Message::SearchInput("lune".into())).await;
        for tab in SearchTab::ALL {
            send(&mut app, Message::SearchTab(tab)).await;
            screens.draw(&app, &format!("{look}-search-{tab:?}"));
        }
        send(&mut app, Message::SearchInput("zzzz".into())).await;
        screens.draw(&app, &format!("{look}-search-nothing"));

        app.toast(ToastKind::Error, "toast");
        for panel in [Panel::Queue, Panel::Lyrics] {
            send(&mut app, Message::TogglePanel(panel)).await;
            screens.draw(&app, &format!("{look}-panel-{panel:?}"));
        }

        send(&mut app, Message::Backend(BackendEvent::Online(false))).await;
        let track = app.playback.queue[0].clone();
        for (name, dialog) in [
            ("add", PlaylistMsg::Pick(vec![track.clone()])),
            ("new", PlaylistMsg::New(vec![track])),
            ("delete", PlaylistMsg::AskDelete(3_000, "Playlist".into())),
        ] {
            send(&mut app, Message::Playlist(dialog)).await;
            show(&mut app).await;
            screens.draw(&app, &format!("{look}-dialog-{name}"));
        }
        send(&mut app, Message::AskResetLook).await;
        screens.draw(&app, &format!("{look}-dialog-reset"));

        send(&mut app, Message::Backend(BackendEvent::Online(true))).await;
        app.dialog = None;
        open_full_screen(&mut app).await;
        screens.draw(&app, &format!("{look}-fullscreen-cover"));
        show_up_next(&mut app, true).await;
        show(&mut app).await;
        screens.draw(&app, &format!("{look}-fullscreen-next"));
        show_up_next(&mut app, false).await;
        send(&mut app, Message::FullScreen(FsMsg::View(FsView::Lyrics))).await;
        screens.draw(&app, &format!("{look}-fullscreen-lyrics"));
        send(&mut app, Message::FullScreen(FsMsg::Close)).await;
        send(
            &mut app,
            Message::Tick(Instant::now() + Duration::from_secs(1)),
        )
        .await;

        let mini = window::Id::unique();
        app.mini_window = Some(mini);
        let size = mini_window_settings().size;
        screens.draw_window(&app, &format!("{look}-mini"), mini, size);
    }
}

fn simulate(app: &App) -> Simulator<'_, Message> {
    let settings = iced::Settings {
        default_font: theme::FONT,
        ..iced::Settings::default()
    };
    let size = main_window_settings().size;
    Simulator::with_size(settings, size, app.view(app.main_window.unwrap()))
}

/// [`simulate`], the window `size` large, the icons drawn.
fn simulate_at(app: &App, size: Size) -> Simulator<'_, Message> {
    let settings = theme::settings();
    Simulator::with_size(settings, size, app.view(app.main_window.unwrap()))
}

fn press(button: iced::mouse::Button) -> [iced::Event; 2] {
    use iced::mouse::Event::{ButtonPressed, ButtonReleased};
    [ButtonPressed(button), ButtonReleased(button)].map(iced::Event::Mouse)
}

#[tokio::test]
async fn the_wheel_scrolls_the_page_through_a_carousel() {
    let app = logged_in(Settings::default()).await;
    let mut ui = simulate(&app);
    let card = ui.find("Flow").unwrap().visible_bounds().unwrap();
    ui.point_at(card.center());
    // As in a real window, the first frame is drawn before the wheel turns.
    let frame = window::Event::RedrawRequested(Instant::now());
    ui.simulate([iced::Event::Window(frame)]);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
        delta: iced::mouse::ScrollDelta::Lines { x: 0.0, y: -2.0 },
    })]);
    let scrolled = ui
        .into_messages()
        .any(|m| matches!(m, Message::Scrolled(y) if y > 0.0));
    assert!(scrolled);
}

#[tokio::test]
async fn track_menu_opens_on_right_click_and_acts_once() {
    let settings = Settings {
        language: Language::French,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    send(&mut app, Message::Navigate(Route::Album(2_000))).await;
    let track = app.albums[&2_000].get().unwrap().tracks[1].clone();

    let mut ui = simulate(&app);
    assert!(ui.find("Lire ensuite").is_err());
    let row = ui
        .find(track.title.as_str())
        .unwrap()
        .visible_bounds()
        .unwrap();
    ui.point_at(row.center());
    ui.simulate(press(iced::mouse::Button::Right));
    ui.click("Lire ensuite").expect("the menu is open");
    assert!(ui.find("Lire ensuite").is_err(), "a choice closes the menu");
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(
            messages.as_slice(),
            [Message::Player(PlayerCommand::PlayNext(tracks))] if tracks == &[track]
        ),
        "{messages:?}"
    );
}

#[tokio::test]
async fn links_in_a_row_do_not_play_the_track() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Playlist(3_001))).await;
    let album = app.playlists[&3_001].get().unwrap().tracks[1].album.clone();
    let mut ui = simulate(&app);
    ui.click(album.title.as_str()).unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(messages.as_slice(), [Message::Navigate(Route::Album(id))] if *id == album.id),
        "{messages:?}"
    );
}

#[tokio::test]
async fn failed_pages_show_an_error_and_retry_on_the_next_visit() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Album(1))).await;
    assert!(matches!(app.albums[&1], Loadable::Failed(_)));
    let _ = app.view(app.main_window.unwrap());
    send(&mut app, Message::Back).await;
    let _unfinished = app.update(Message::Forward);
    assert!(app.albums[&1].is_loading());
}

/// Every control of the settings page changes a setting, and the result survives the file
/// format `Settings::load`/`save` use.
#[tokio::test]
async fn settings_round_trip() {
    use crate::pages::settings::EqPreset;
    let mut app = logged_in(Settings::default()).await;
    let changes = vec![
        SettingsMsg::Theme(ThemePreset::Light),
        SettingsMsg::Accent("#14b8a6".into()),
        SettingsMsg::DynamicAccent(false),
        SettingsMsg::Scale(1.25),
        SettingsMsg::CompactLists(true),
        SettingsMsg::Animations(false),
        SettingsMsg::Backdrop(WindowBackdrop::Mica),
        SettingsMsg::AppIcon(AppIcon::Tinted),
        SettingsMsg::StartPage(StartPage::Last),
        SettingsMsg::OutputDevice(Some("Casque".into())),
        SettingsMsg::StreamingQuality(AudioQuality::Flac),
        SettingsMsg::DownloadQuality(AudioQuality::Mp3_128),
        SettingsMsg::Normalize(false),
        SettingsMsg::Gapless(false),
        SettingsMsg::Crossfade(4.5),
        SettingsMsg::ExclusiveMode(true),
        SettingsMsg::EqEnabled(true),
        SettingsMsg::EqPreset(EqPreset::Rock),
        SettingsMsg::EqBand(3, -4.5),
        SettingsMsg::EqPreamp(-3.0),
        SettingsMsg::DiscordEnabled(false),
        SettingsMsg::DiscordWhenPaused(true),
        SettingsMsg::DiscordCover(false),
        SettingsMsg::DiscordButtons(false),
        SettingsMsg::DownloadFolder(Some(PathBuf::from("D:/Musique"))),
        SettingsMsg::Concurrent(6),
        SettingsMsg::OnMetered(true),
        SettingsMsg::MaxSizeMb(10_000),
        SettingsMsg::AutoCheck(false),
        SettingsMsg::AutoInstall(false),
        SettingsMsg::Channel(UpdateChannel::Beta),
        SettingsMsg::CloseToTray(false),
        SettingsMsg::StartWithWindows(true),
        SettingsMsg::StartMinimized(true),
        SettingsMsg::MediaKeys(false),
        SettingsMsg::GlobalHotkeys(true),
        SettingsMsg::Notifications(true),
        SettingsMsg::RemotePort(50_000),
        SettingsMsg::Language(Language::English),
    ];
    for change in changes {
        let before = app.settings.clone();
        send(&mut app, Message::Settings(change.clone())).await;
        assert_ne!(app.settings, before, "{change:?} changes nothing");
        // A library that moved is on disk at once; the rest is saved a little later.
        let moved = matches!(change, SettingsMsg::DownloadFolder(_));
        assert!(app.settings_dirty.is_some() != moved);
    }
    let json = serde_json::to_string(&app.settings).unwrap();
    let reloaded: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(reloaded, app.settings);

    // Live effect, and the same look after a restart.
    for app in [&app, &new_app(reloaded)] {
        assert!(!app.preset().dark);
        assert_eq!(theme::to_hex(app.accent()), "#14B8A6");
        assert_eq!(app.scale_factor(app.main_window.unwrap()), 1.25);
        assert_eq!(app.i18n.lang, Lang::En);
        let eq = &app.settings.audio.equalizer;
        assert_eq!((eq.preset.as_str(), eq.bands_db[3]), ("Custom", -4.5));
        let look = &app.settings.appearance;
        assert_eq!(look.backdrop, WindowBackdrop::Mica);
        assert_eq!(look.app_icon, AppIcon::Tinted);
        assert_eq!(look.start_page, StartPage::Last);
    }
}

#[tokio::test]
async fn every_preset_switches_live() {
    let mut app = logged_in(Settings::default()).await;
    let mut seen = Vec::new();
    for theme in ThemePreset::ALL {
        send(&mut app, Message::Settings(SettingsMsg::Theme(theme))).await;
        let pal = app.pal();
        assert_eq!(app.preset().dark, pal.dark);
        if theme != ThemePreset::System {
            assert!(!seen.contains(&pal.bg), "{theme:?} looks like another one");
        }
        seen.push(pal.bg);
    }
    // Système follows Windows as it switches.
    send(&mut app, Message::SystemTheme(Mode::Light)).await;
    assert!(!app.pal().dark);
    send(&mut app, Message::SystemTheme(Mode::Dark)).await;
    assert!(app.pal().dark);
}

/// "Réinitialiser la personnalisation" asks first, then puts only the look back.
#[tokio::test]
async fn resetting_the_look_asks_and_leaves_the_rest() {
    let mut app = logged_in(Settings::default()).await;
    for change in [
        SettingsMsg::Theme(ThemePreset::Midnight),
        SettingsMsg::Accent("#3B82F6".into()),
        SettingsMsg::Backdrop(WindowBackdrop::Acrylic),
        SettingsMsg::AppIcon(AppIcon::Light),
        SettingsMsg::StartPage(StartPage::Search),
        SettingsMsg::Scale(1.5),
        SettingsMsg::Language(Language::English),
        SettingsMsg::Crossfade(3.0),
    ] {
        send(&mut app, Message::Settings(change)).await;
    }
    send(&mut app, Message::AskResetLook).await;
    assert!(matches!(app.dialog, Some(Dialog::ResetLook)));
    assert_eq!(app.settings.appearance.theme, ThemePreset::Midnight);
    send(&mut app, Message::CloseDialog).await;
    assert_eq!(app.settings.appearance.theme, ThemePreset::Midnight);

    send(&mut app, Message::AskResetLook).await;
    send(&mut app, Message::ResetLook).await;
    assert!(app.dialog.is_none());
    assert_eq!(app.settings.appearance, Appearance::default());
    assert_eq!(app.accent_input, "#FF4F1F");
    assert_eq!(app.settings.language, Language::English);
    assert_eq!(app.settings.audio.crossfade_secs, 3.0);
    assert!(app.settings_dirty.is_some());
    assert!(app.toasts.iter().any(|t| t.kind == ToastKind::Success));
}

#[tokio::test]
async fn importing_settings_applies_them_or_says_why_not() {
    // The toasts are checked in French: don't depend on the machine's language.
    let mut app = logged_in(Settings {
        language: Language::French,
        ..Settings::default()
    })
    .await;
    let mut other = Settings::default();
    other.appearance.theme = ThemePreset::Rouille;
    other.appearance.accent = "#A238FF".into();
    other.language = Language::English;
    other.downloads.folder = Some(PathBuf::from("Z:/Elsewhere"));

    let before = app.settings.clone();
    for junk in [
        "{ not json",
        r#"{"theme":"Dark"}"#,
        r#"{"app":"DeezRust","format":1,"settings":{"audio":{"volume":9}}}"#,
    ] {
        app.toasts.clear();
        send(&mut app, Message::SettingsFileRead(Some(Ok(junk.into())))).await;
        assert_eq!(app.settings, before, "{junk}");
        let toast = app.toasts.last().expect("the user is told");
        assert_eq!(toast.kind, ToastKind::Error);
        assert!(
            toast.text.starts_with("Import impossible"),
            "{}",
            toast.text
        );
    }
    app.toasts.clear();
    send(
        &mut app,
        Message::SettingsFileRead(Some(Err("disque".into()))),
    )
    .await;
    assert_eq!(app.toasts.last().map(|t| t.kind), Some(ToastKind::Error));
    // Giving up the file dialog changes nothing and says nothing.
    app.toasts.clear();
    send(&mut app, Message::SettingsFileRead(None)).await;
    assert!(app.toasts.is_empty());

    send(
        &mut app,
        Message::SettingsFileRead(Some(Ok(other.export()))),
    )
    .await;
    assert_eq!(app.settings.appearance.theme, ThemePreset::Rouille);
    assert_eq!(app.settings.appearance.accent, "#A238FF");
    // Live: the language switched, and the library did not move.
    assert_eq!(app.i18n.lang, Lang::En);
    assert_eq!(app.settings.downloads.folder, None);
    assert!(app.settings_dirty.is_some());
    assert_eq!(app.toasts.last().map(|t| t.kind), Some(ToastKind::Success));
}

/// Where DeezRust opens, for each start page; without network, on the downloads whatever the
/// setting.
#[tokio::test]
async fn the_app_opens_on_the_chosen_start_page() {
    for (page, last, expected) in [
        (StartPage::Home, None, Route::Home),
        (StartPage::Flow, None, Route::Home),
        (StartPage::Library, None, Route::Favourites),
        (StartPage::Search, None, Route::Search),
        (StartPage::Downloaded, None, Route::Downloaded),
        (StartPage::Last, Some("album/2000"), Route::Album(2_000)),
        (StartPage::Last, Some("nowhere"), Route::Home),
        (StartPage::Last, None, Route::Home),
    ] {
        let mut settings = Settings::default();
        settings.appearance.start_page = page;
        settings.last_page = last.map(str::to_owned);
        let app = logged_in(settings).await;
        assert_eq!(app.history.current(), &expected, "{page:?} {last:?}");
        // Flow plays at once, in place of the queue left paused; nothing else plays.
        assert_eq!(app.playback.playing, page == StartPage::Flow, "{page:?}");
    }

    let mut settings = Settings::default();
    settings.appearance.start_page = StartPage::Search;
    let mut app = new_app(settings);
    let user = app.backend.restore_session().await.unwrap().unwrap().user;
    let offline = Message::SessionRestored(Ok(Some(SignedIn {
        user,
        offline: true,
    })));
    send(&mut app, offline).await;
    assert_eq!(app.history.current(), &Route::Downloaded);
}

#[tokio::test]
async fn flow_does_not_start_by_itself_out_of_sight() {
    let mut settings = Settings::default();
    settings.appearance.start_page = StartPage::Flow;
    let mut app = new_app(settings);
    app.quiet_start = true;
    let restored = app.backend.restore_session().await;
    send(&mut app, Message::SessionRestored(restored)).await;
    assert_eq!(app.history.current(), &Route::Home);
    assert!(!app.playback.playing);
}

/// Flow's cover drifts while Flow plays, and only then; it stays where it was when Flow pauses.
#[tokio::test]
async fn flows_cover_drifts_only_while_flow_plays() {
    let mut settings = Settings::default();
    settings.appearance.start_page = StartPage::Flow;
    let mut app = logged_in(settings).await;
    assert!(app.flow_queue && app.playback.playing);
    let start = Instant::now();
    // Two ticks 100 ms apart (the first only starts the clock).
    let ticks = |app: &mut App, from: Duration| {
        for at in [from, from + Duration::from_millis(100)] {
            let _ = app.update(Message::Tick(start + at));
        }
    };
    ticks(&mut app, Duration::ZERO);
    let drifted = app.flow_drift;
    assert!((drifted - 0.1).abs() < 1e-3, "{drifted}");

    // Paused, it holds still.
    app.playback.playing = false;
    ticks(&mut app, Duration::from_secs(1));
    assert_eq!(app.flow_drift, drifted);

    // Something else plays: still too.
    send(
        &mut app,
        Message::PlayCollection(Collection::Album(2_000), false),
    )
    .await;
    sync(&mut app).await;
    assert!(!app.flow_queue && app.playback.playing);
    ticks(&mut app, Duration::from_secs(2));
    assert_eq!(app.flow_drift, drifted);
}

/// The page is remembered as the user goes, and saved only when it is the start page.
#[tokio::test]
async fn the_last_page_is_remembered() {
    let mut app = logged_in(Settings::default()).await;
    app.settings_dirty = None;
    send(&mut app, Message::Navigate(Route::Album(2_000))).await;
    assert_eq!(app.settings.last_page.as_deref(), Some("album/2000"));
    assert!(
        app.settings_dirty.is_none(),
        "not the start page: not saved"
    );

    send(
        &mut app,
        Message::Settings(SettingsMsg::StartPage(StartPage::Last)),
    )
    .await;
    app.settings_dirty = None;
    send(&mut app, Message::Navigate(Route::Artist(1_000))).await;
    assert!(app.settings_dirty.is_some());
    let reopened = logged_in(app.settings.clone()).await;
    assert_eq!(reopened.history.current(), &Route::Artist(1_000));
}

/// Where Windows has no material for the title bar, the choice is greyed out and shows "Aucun".
/// On other systems there is no such setting.
#[tokio::test]
async fn the_title_bar_material_is_greyed_out_where_windows_has_none() {
    let settings = Settings {
        language: Language::French,
        ..Settings::default()
    };
    // Tall enough for the whole section.
    let size = Size::new(1320.0, 2400.0);
    for (materials, takes) in [(None, true), (Some(true), true), (Some(false), false)] {
        let mut app = logged_in(settings.clone()).await;
        send(&mut app, Message::Navigate(Route::Settings)).await;
        app.materials = materials;
        let mut ui = simulate_at(&app, size);
        ui.find("Icône de l'application")
            .expect("the section shows");
        if !cfg!(windows) {
            assert!(ui.find("Mica").is_err());
            assert!(ui.find("Barre de titre").is_err());
            continue;
        }
        ui.click("Mica").expect("the Mica choice is shown");
        let picked = ui.into_messages().any(|m| {
            matches!(
                m,
                Message::Settings(SettingsMsg::Backdrop(WindowBackdrop::Mica))
            )
        });
        assert_eq!(picked, takes, "{materials:?}");
        let mut ui = simulate_at(&app, size);
        let note = ui.find("Nécessite Windows 11 (version 22H2 ou plus récente).");
        assert_eq!(note.is_ok(), !takes, "{materials:?}");
    }
}

#[tokio::test]
async fn accent_field_accepts_only_valid_colours() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::AccentInput("#12".into())).await;
    assert_eq!(app.settings.appearance.accent, "#FF4F1F");
    assert_eq!(app.accent_input, "#12");
    send(&mut app, Message::AccentInput("#123456".into())).await;
    assert_eq!(app.settings.appearance.accent, "#123456");
}

#[tokio::test]
async fn dynamic_accent_follows_the_cover() {
    let mut app = logged_in(Settings::default()).await;
    let chosen = theme::parse_hex(&app.settings.appearance.accent).unwrap();
    assert_ne!(app.accent(), chosen);
    send(
        &mut app,
        Message::Settings(SettingsMsg::DynamicAccent(false)),
    )
    .await;
    assert_eq!(app.accent(), chosen);
}

#[tokio::test]
async fn playing_an_album_fills_the_queue() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Album(2_000))).await;
    send(&mut app, Message::PlayFrom(TrackSource::Album(2_000), 2)).await;
    sync(&mut app).await;
    let tracks = &app.albums[&2_000].get().unwrap().tracks;
    assert_eq!(&app.playback.queue, tracks);
    assert_eq!(app.playback.index, Some(2));
    assert_eq!(app.playback.track.as_ref(), Some(&tracks[2]));
    assert!(app.playback.playing);
}

#[tokio::test]
async fn seeking_previews_then_commits() {
    let mut app = logged_in(Settings::default()).await;
    let duration = app.playback.duration_ms;
    send(&mut app, Message::SeekDrag(0.5)).await;
    assert!(app.playback.shown_position().abs_diff(duration / 2) < 50);
    assert_eq!(app.playback.position_ms, 42_000);
    send(&mut app, Message::SeekRelease).await;
    sync(&mut app).await;
    assert_eq!(app.playback.seeking, None);
    assert!(app.playback.position_ms.abs_diff(duration / 2) < 50);
}

#[tokio::test]
async fn mute_restores_the_volume() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Volume(0.6)).await;
    send(&mut app, Message::ToggleMute).await;
    assert_eq!(app.playback.volume, 0.0);
    send(&mut app, Message::ToggleMute).await;
    assert_eq!(app.playback.volume, 0.6);
    // Muted before a restart: there is no volume to restore.
    send(&mut app, Message::Volume(0.0)).await;
    send(&mut app, Message::ToggleMute).await;
    assert_eq!(app.playback.volume, 0.5);
}

#[tokio::test]
async fn lyrics_follow_the_position() {
    let mut app = logged_in(Settings::default()).await;
    let track = app
        .playback
        .queue
        .iter()
        .position(|t| t.has_lyrics)
        .unwrap();
    send(&mut app, Message::Player(PlayerCommand::JumpTo(track))).await;
    sync(&mut app).await;
    send(&mut app, Message::TogglePanel(Panel::Lyrics)).await;
    let id = app.playback.track.as_ref().unwrap().id;
    let third = app.lyrics[&id].get().unwrap().as_ref().unwrap().synced[3].start_ms;
    let at = |position_ms| {
        Message::Backend(BackendEvent::Player(PlayerEvent::Position {
            position_ms,
            duration_ms: 200_000,
        }))
    };
    send(&mut app, at(third - 1)).await;
    assert_eq!(app.lyric_line, Some(2));
    send(&mut app, at(third)).await;
    assert_eq!(app.lyric_line, Some(3));
    send(&mut app, at(0)).await;
    assert_eq!(app.lyric_line, None);
}

#[tokio::test]
async fn favourites_toggle_both_ways() {
    let mut app = logged_in(Settings::default()).await;
    let track = app.library.favourites.get().unwrap()[0].clone();
    send(&mut app, Message::ToggleFavourite(track.clone())).await;
    assert!(!app.favourite_ids.contains(&track.id));
    send(&mut app, Message::ToggleFavourite(track.clone())).await;
    assert!(app.favourite_ids.contains(&track.id));
    assert_eq!(app.library.favourites.get().unwrap()[0].id, track.id);
}

#[tokio::test]
async fn clearing_the_offline_library_asks_first() {
    let mut app = logged_in(Settings::default()).await;
    assert!(app
        .downloads
        .items
        .iter()
        .any(|d| d.state == DownloadState::Done));
    send(&mut app, Message::ConfirmClearOffline(true)).await;
    assert!(app.confirm_clear);
    assert!(!app.downloads.items.is_empty());
    send(&mut app, Message::ClearOffline).await;
    sync(&mut app).await;
    assert!(!app.confirm_clear && app.downloads.items.is_empty());
}

#[tokio::test]
async fn login_and_logout() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Playlist(3_001))).await;
    send(&mut app, Message::Login(LoginMsg::Logout)).await;
    assert!(matches!(app.session, Session::LoggedOut(_)));
    assert!(app.playlists.is_empty() && app.favourite_ids.is_empty());

    send(&mut app, Message::Login(LoginMsg::ArlChanged("bad".into()))).await;
    send(&mut app, Message::Login(LoginMsg::SubmitArl)).await;
    match &app.session {
        Session::LoggedOut(form) => assert!(form.error.is_some() && !form.busy),
        other => panic!("{other:?}"),
    }
    send(
        &mut app,
        Message::Login(LoginMsg::ArlChanged("a".repeat(192))),
    )
    .await;
    send(&mut app, Message::Login(LoginMsg::SubmitArl)).await;
    assert!(matches!(app.session, Session::LoggedIn(_)));
    assert!(app.home.get().is_some());
}

fn key(key: keyboard::Key, modifiers: keyboard::Modifiers) -> Message {
    let iced::Event::Keyboard(event) = iced_test::simulator::press_key(key, None) else {
        unreachable!("press_key makes a keyboard event");
    };
    match event {
        keyboard::Event::KeyPressed {
            key,
            modified_key,
            physical_key,
            location,
            repeat,
            text,
            ..
        } => Message::Key(keyboard::Event::KeyPressed {
            key,
            modified_key,
            physical_key,
            location,
            modifiers,
            repeat,
            text,
        }),
        other => Message::Key(other),
    }
}

#[tokio::test]
async fn keyboard_shortcuts() {
    use keyboard::key::Named;
    use keyboard::{Key, Modifiers};
    let mut app = logged_in(Settings::default()).await;
    let none = Modifiers::empty();

    send(&mut app, key(Key::Named(Named::Space), none)).await;
    sync(&mut app).await;
    assert!(app.playback.playing);
    send(
        &mut app,
        key(Key::Named(Named::ArrowRight), Modifiers::CTRL),
    )
    .await;
    sync(&mut app).await;
    assert_eq!(app.playback.index, Some(1));
    send(&mut app, key(Key::Named(Named::ArrowLeft), Modifiers::CTRL)).await;
    sync(&mut app).await;
    assert_eq!(app.playback.index, Some(0));

    send(&mut app, key(Key::Character("f".into()), Modifiers::CTRL)).await;
    assert_eq!(app.history.current(), &Route::Search);
    send(&mut app, key(Key::Named(Named::ArrowLeft), Modifiers::ALT)).await;
    assert_eq!(app.history.current(), &Route::Home);
    send(&mut app, key(Key::Named(Named::ArrowRight), Modifiers::ALT)).await;
    assert_eq!(app.history.current(), &Route::Search);
}

#[tokio::test]
async fn mini_player_opens_once_and_closes() {
    let mut app = logged_in(Settings::default()).await;
    let _open = app.update(Message::ToggleMini);
    let mini = app.mini_window.expect("known before the window is up");
    assert_ne!(app.main_window, Some(mini));
    let _opened = app.update(Message::WindowOpened(mini));
    assert_eq!(app.mini_window, Some(mini));
    let _closed = app.update(Message::WindowClosed(mini));
    assert_eq!(app.mini_window, None);
}

#[tokio::test]
async fn mini_player_buttons_work_and_the_rest_drags_the_window() {
    let mut app = logged_in(Settings::default()).await;
    let mini = window::Id::unique();
    app.mini_window = Some(mini);
    let settings = iced::Settings {
        default_font: theme::FONT,
        ..iced::Settings::default()
    };
    let size = mini_window_settings().size;
    let mut ui = Simulator::with_size(settings, size, app.view(mini));
    for point in [(371.0, 29.0), (254.0, 82.0), (150.0, 120.0)] {
        ui.point_at(iced::Point::from(point));
        ui.simulate(press(iced::mouse::Button::Left));
    }
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(
            messages.as_slice(),
            [
                Message::ToggleMini,
                Message::Player(PlayerCommand::TogglePause),
                Message::MiniDrag
            ]
        ),
        "{messages:?}"
    );
}

#[tokio::test]
async fn pictures_load_when_they_come_into_view() {
    let mut app = logged_in(Settings::default()).await;
    let track = app.library.favourites.get().unwrap()[0].clone();
    let tracks: Vec<Track> = (0..3_000)
        .map(|i| {
            let mut track = track.clone();
            track.id = 900_000 + i;
            track.album.cover.md5 = format!("cover-{i}");
            track
        })
        .collect();
    app.library.favourites = Loadable::Loaded(tracks);
    app.history.push(Route::Favourites);
    let loaded = show(&mut app).await;
    assert!(
        (10..60).contains(&loaded),
        "{loaded} pictures for one screen"
    );
    assert_eq!(show(&mut app).await, 0, "nothing loads twice");
}

#[tokio::test]
async fn logging_in_from_the_deezer_window() {
    let mut app = new_app(Settings::default());
    app.session = Session::LoggedOut(LoginForm::default());
    let window = app.update(Message::Login(LoginMsg::WithDeezer));
    let is_open = |app: &App| match &app.session {
        Session::LoggedOut(form) => form.window,
        other => panic!("{other:?}"),
    };
    assert!(is_open(&app));
    // Closed without logging in: back to the form, with no complaint.
    send(&mut app, Message::Login(LoginMsg::WindowDone(Ok(None)))).await;
    assert!(!is_open(&app));
    settle(&mut app, window).await;
    assert!(matches!(app.session, Session::LoggedIn(_)));
    // A late answer does not log out.
    let late = Err(BackendError::new("late"));
    send(&mut app, Message::Login(LoginMsg::WindowDone(late))).await;
    assert!(matches!(app.session, Session::LoggedIn(_)));
}

#[tokio::test]
async fn an_expired_session_goes_back_to_login_and_says_why() {
    let mut app = logged_in(Settings::default()).await;
    send(
        &mut app,
        Message::Backend(BackendEvent::SignedOut("expired".into())),
    )
    .await;
    match &app.session {
        Session::LoggedOut(form) => assert_eq!(form.error.as_deref(), Some("expired")),
        other => panic!("{other:?}"),
    }
    assert!(app.library.favourites.is_loading() && app.own_playlists.is_empty());
    // The calls that failed with it say nothing more.
    let refused = BackendError::with_kind(ErrorKind::SignedOut, "expired");
    send(&mut app, Message::Done(Err(refused))).await;
    assert!(app.toasts.is_empty());
}

#[tokio::test]
async fn without_network_at_start_the_session_is_tried_again() {
    let mut app = new_app(Settings::default());
    let down = || BackendError::with_kind(ErrorKind::Network, "down");
    send(&mut app, Message::SessionRestored(Err(down()))).await;
    assert!(matches!(&app.session, Session::Unreachable(e) if e == "down"));
    send(&mut app, Message::RetrySession).await;
    assert!(matches!(app.session, Session::LoggedIn(_)));
}

#[tokio::test]
async fn a_network_loss_shows_a_banner_and_failed_pages_come_back() {
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    // Some music is downloaded: it says so.
    let banner = app.i18n.t("offline.banner_downloads");
    assert!(simulate(&app).find(banner).is_err());
    send(&mut app, Message::Navigate(Route::Album(2_000))).await;
    let down = BackendError::with_kind(ErrorKind::Network, "down");
    app.albums
        .insert(2_000, Loadable::Failed(down.text.clone()));
    send(&mut app, Message::Backend(BackendEvent::Online(false))).await;
    assert!(simulate(&app).find(banner).is_ok());
    // What was loaded stays; the failure is told once.
    for _ in 0..2 {
        let failed = Loaded::Favourites(Err(down.clone()));
        send(&mut app, Message::Loaded(Box::new(failed))).await;
    }
    assert!(app.library.favourites.get().is_some());
    assert_eq!(app.toasts.len(), 1);

    send(&mut app, Message::Backend(BackendEvent::Online(true))).await;
    assert!(simulate(&app).find(banner).is_err());
    assert!(app.albums[&2_000].get().is_some());
}

#[tokio::test]
async fn own_playlists_can_be_created_changed_and_deleted() {
    let mut app = logged_in(Settings::default()).await;
    let tracks = app.library.favourites.get().unwrap()[..3].to_vec();
    let playlist = |msg| Message::Playlist(msg);
    let named = |app: &App, title: &str| {
        let list = app.library.playlists.get().unwrap();
        list.iter().find(|p| p.title == title).map(|p| p.id)
    };

    send(&mut app, playlist(PlaylistMsg::New(tracks[..2].to_vec()))).await;
    send(&mut app, playlist(PlaylistMsg::Submit)).await;
    assert!(app.dialog.is_some(), "a name is needed");
    send(&mut app, playlist(PlaylistMsg::Title(" Mine ".into()))).await;
    send(&mut app, playlist(PlaylistMsg::Submit)).await;
    assert!(app.dialog.is_none());
    let id = named(&app, "Mine").expect("in the sidebar");
    assert!(app.own_playlists.contains(&id));

    send(&mut app, playlist(PlaylistMsg::Pick(tracks[2..].to_vec()))).await;
    send(&mut app, playlist(PlaylistMsg::AddTo(id, "Mine".into()))).await;
    send(&mut app, Message::Navigate(Route::Playlist(id))).await;
    let shown = |app: &App| app.playlists[&id].get().unwrap().tracks.clone();
    assert_eq!(shown(&app), tracks);

    send(
        &mut app,
        playlist(PlaylistMsg::Remove(id, Box::new(tracks[0].clone()))),
    )
    .await;
    assert_eq!(shown(&app), tracks[1..]);

    send(&mut app, playlist(PlaylistMsg::Rename(id, "Mine".into()))).await;
    send(&mut app, playlist(PlaylistMsg::Title("Other".into()))).await;
    send(&mut app, playlist(PlaylistMsg::Submit)).await;
    assert_eq!(named(&app, "Other"), Some(id));

    send(
        &mut app,
        playlist(PlaylistMsg::AskDelete(id, "Other".into())),
    )
    .await;
    assert!(named(&app, "Other").is_some(), "asks first");
    send(&mut app, playlist(PlaylistMsg::Submit)).await;
    assert_eq!(named(&app, "Other"), None);
    assert_eq!(app.history.current(), &Route::Playlists);
}

#[tokio::test]
async fn escape_closes_a_dialog_and_keys_stay_in_it() {
    use keyboard::{key::Named, Key, Modifiers};
    let mut app = logged_in(Settings::default()).await;
    let playing = app.playback.playing;
    send(&mut app, Message::Playlist(PlaylistMsg::New(Vec::new()))).await;
    assert!(matches!(app.dialog, Some(Dialog::Name { .. })));
    send(&mut app, key(Key::Named(Named::Space), Modifiers::empty())).await;
    sync(&mut app).await;
    assert_eq!(app.playback.playing, playing);
    send(&mut app, key(Key::Named(Named::Escape), Modifiers::empty())).await;
    assert!(app.dialog.is_none());
}

#[tokio::test]
async fn albums_and_artists_are_saved_to_the_library() {
    let mut app = logged_in(Settings::default()).await;
    for (route, collection) in [
        (Route::Album(2_001), Collection::Album(2_001)),
        (Route::Artist(1_000), Collection::Artist(1_000)),
        (Route::Playlist(3_001), Collection::Playlist(3_001)),
    ] {
        send(&mut app, Message::Navigate(route)).await;
        let before = app.is_saved(&collection);
        for expected in [!before, before] {
            send(&mut app, Message::ToggleSaved(collection.clone())).await;
            assert_eq!(app.is_saved(&collection), expected, "{collection:?}");
        }
    }
}

#[tokio::test]
async fn a_mix_says_where_it_comes_from_and_shuffling_starts_anywhere() {
    let mut app = logged_in(Settings::default()).await;
    let loaded = |tracks: Vec<Track>, shuffle| Message::CollectionLoaded {
        tracks: Ok(tracks),
        shuffle,
        mix: None,
    };
    let tracks = app.library.favourites.get().unwrap().clone();
    let mut starts = HashSet::new();
    for _ in 0..40 {
        send(&mut app, loaded(tracks.clone(), true)).await;
        sync(&mut app).await;
        starts.insert(app.playback.track.as_ref().unwrap().id);
    }
    assert!(starts.len() > 1);
    send(&mut app, loaded(Vec::new(), false)).await;
    let nothing = app.i18n.t("toast.nothing_to_play");
    assert!(app.toasts.iter().any(|t| t.text == nothing));
    assert!(app.playback.track.is_some(), "what plays goes on");
}

#[tokio::test]
async fn episodes_play_from_their_podcast() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Podcast(4_000))).await;
    let podcast = app.podcasts[&4_000].get().unwrap().clone();
    let source = TrackSource::Podcast(4_000);
    send(&mut app, Message::PlayFrom(source, 1)).await;
    sync(&mut app).await;
    let expected = episode_track(&podcast.episodes[1], &podcast.title);
    assert_eq!(app.playback.track.as_ref(), Some(&expected));
    // Its title in the player bar leads back to the podcast.
    send(&mut app, Message::Navigate(Route::Home)).await;
    let mut ui = simulate(&app);
    ui.click(expected.title.as_str()).unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(
            messages.as_slice(),
            [Message::Navigate(Route::Podcast(4_000))]
        ),
        "{messages:?}"
    );
}

#[tokio::test]
async fn without_network_the_app_starts_on_the_downloads() {
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = new_app(settings);
    let user = app.backend.restore_session().await.unwrap().unwrap().user;
    let signed_in = |offline| {
        let user = user.clone();
        Message::SessionRestored(Ok(Some(SignedIn { user, offline })))
    };
    send(&mut app, signed_in(true)).await;
    assert!(matches!(app.session, Session::LoggedIn(_)) && !app.online);
    assert_eq!(app.history.current(), &Route::Downloaded);
    let library = app.library.offline.get().expect("read without network");
    assert!(!library.tracks.is_empty() && !library.albums.is_empty());
    // Nothing was asked of Deezer.
    assert!(app.library.favourites.get().is_none() && app.toasts.is_empty());

    // Still no network at the next try: the user stays where they went.
    send(&mut app, Message::Navigate(Route::Settings)).await;
    send(&mut app, signed_in(true)).await;
    assert_eq!(app.history.current(), &Route::Settings);

    send(&mut app, Message::Backend(BackendEvent::Online(true))).await;
    assert!(!app.account_pending);
    assert!(app.library.favourites.get().is_some());
    assert_eq!(app.history.current(), &Route::Settings);
}

#[tokio::test]
async fn downloads_pause_resume_and_go() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Downloads)).await;
    let running = app.downloads.items.iter();
    let key = running
        .clone()
        .find(|d| d.state == DownloadState::Downloading)
        .unwrap()
        .key;
    let state = |app: &App| app.downloads.get(key).map(|d| d.state.clone());
    let change = |action| Message::ChangeDownload(key, action);
    send(&mut app, change(DownloadAction::Pause)).await;
    sync(&mut app).await;
    assert_eq!(state(&app), Some(DownloadState::Paused));
    send(&mut app, change(DownloadAction::Resume)).await;
    sync(&mut app).await;
    assert_eq!(state(&app), Some(DownloadState::Queued));
    send(&mut app, change(DownloadAction::Remove)).await;
    sync(&mut app).await;
    assert_eq!(state(&app), None);

    send(&mut app, Message::PauseDownloads(true)).await;
    sync(&mut app).await;
    let held = app.i18n.t("downloads.held_paused");
    assert!(simulate(&app).find(held).is_ok());
    send(&mut app, Message::PauseDownloads(false)).await;
    sync(&mut app).await;
    assert!(simulate(&app).find(held).is_err());
}

#[tokio::test]
async fn an_update_is_offered_until_put_off_or_skipped() {
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    let available = |version: &str| {
        Message::Backend(BackendEvent::Update(UpdateStatus::Available {
            version: version.into(),
            notes: "## New\n- **Mini player**".into(),
        }))
    };
    let shown = |app: &App, text: &str| simulate(app).find(text.to_owned()).is_ok();
    send(&mut app, available("0.2.0")).await;
    assert!(shown(&app, "Update 0.2.0 available"));
    send(&mut app, Message::ShowUpdateNotes).await;
    assert!(shown(&app, "New\n• Mini player"));
    send(&mut app, Message::CloseDialog).await;
    assert!(app.dialog.is_none());

    send(&mut app, Message::DismissUpdate).await;
    assert!(!shown(&app, "Update 0.2.0 available"));
    // Found again by the next check, then another one comes out.
    send(&mut app, available("0.2.0")).await;
    assert!(!shown(&app, "Update 0.2.0 available"));
    send(&mut app, available("0.3.0")).await;
    assert!(shown(&app, "Update 0.3.0 available"));
    send(&mut app, Message::SkipUpdate).await;
    sync(&mut app).await;
    assert!(app.update_offer().is_none());
}

#[tokio::test]
async fn the_licences_of_the_fonts_are_shown() {
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    send(&mut app, Message::Navigate(Route::Settings)).await;
    let wanted = {
        let mut ui = simulate_at(&app, Size::new(1_320.0, 3_000.0));
        ui.click("Licences").expect("in the About section");
        ui.into_messages().collect::<Vec<_>>()
    };
    for message in wanted {
        send(&mut app, message).await;
    }
    for notice in [
        include_str!("../../assets/fonts/Inter-LICENSE.txt"),
        include_str!("../../assets/fonts/Lucide-LICENSE.txt"),
    ] {
        assert!(simulate(&app).find(notice).is_ok());
    }
    Screens::new().await.draw(&app, "licences");
}

#[tokio::test]
async fn closing_hides_in_the_tray_only_when_it_can_come_back() {
    let mut app = logged_in(Settings::default()).await;
    let main = app.main_window.unwrap();
    assert!(app.settings.system.close_to_tray);
    app.tray = true;
    let _hide = app.update(Message::CloseRequested(main));
    assert!(app.main_hidden);
    let _show = app.update(Message::Desktop(DesktopEvent::ShowWindow));
    assert!(!app.main_hidden);

    // The tray goes away: the window comes back.
    let _hide = app.update(Message::CloseRequested(main));
    let _show = app.update(Message::Desktop(DesktopEvent::TrayAvailable(false)));
    assert!(!app.main_hidden && !app.tray);
    let _nothing = app.update(Message::Desktop(DesktopEvent::TrayAvailable(true)));
    assert!(app.tray);

    // No tray, or not wanted: closing quits.
    app.tray = false;
    let _quit = app.update(Message::CloseRequested(main));
    assert!(!app.main_hidden);
    app.tray = true;
    app.settings.system.close_to_tray = false;
    let _quit = app.update(Message::CloseRequested(main));
    assert!(!app.main_hidden);
}

/// Wayland cannot hide a window: it is closed without quitting, and another one opens.
#[tokio::test]
async fn hiding_on_wayland_closes_the_window_and_opens_another() {
    let mut app = logged_in(Settings::default()).await;
    let main = app.main_window.unwrap();
    app.tray = true;
    app.hides_by_closing = true;
    let _hide = app.update(Message::CloseRequested(main));
    assert!(app.main_hidden && app.main_window.is_none());
    let _size = app.update(Message::MainSize(Size::new(1000.0, 700.0)));
    let _closed = app.update(Message::WindowClosed(main));
    assert!(app.main_hidden, "it did not quit or come back");

    let _show = app.update(Message::Desktop(DesktopEvent::ShowWindow));
    let again = app.main_window.expect("another window");
    assert!(again != main && !app.main_hidden);
    assert_eq!(app.main_size, Some(Size::new(1000.0, 700.0)));
}

/// Linux desktops without a notification area do not offer to close there.
#[tokio::test]
async fn closing_to_the_tray_is_offered_where_there_is_one() {
    let settings = Settings {
        language: Language::French,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    send(&mut app, Message::Navigate(Route::Settings)).await;
    app.settings_section = SettingsSection::System;
    for tray in [true, false] {
        app.tray = tray;
        let mut ui = simulate_at(&app, Size::new(1320.0, 1600.0));
        ui.find("Démarrer en fenêtre réduite")
            .expect("the section shows");
        let offered = ui.find("Fermer dans la zone de notification").is_ok();
        assert_eq!(offered, tray || cfg!(windows));
    }
}

#[tokio::test]
async fn media_keys_and_the_tray_drive_the_player() {
    let mut app = logged_in(Settings::default()).await;
    let mut press = async |event| {
        send(&mut app, Message::Desktop(event)).await;
        sync(&mut app).await;
        app.playback.clone()
    };
    // Pausing what does not play changes nothing.
    assert!(!press(DesktopEvent::Pause).await.playing);
    assert!(press(DesktopEvent::Play).await.playing);
    assert!(press(DesktopEvent::Play).await.playing);
    assert!(!press(DesktopEvent::TogglePlayPause).await.playing);
    assert_eq!(press(DesktopEvent::Next).await.index, Some(1));
    let seek = DesktopEvent::SeekTo(Duration::from_secs(30));
    assert_eq!(press(seek).await.position_ms, 30_000);
    let back = DesktopEvent::SeekBy {
        forward: false,
        amount: Duration::from_secs(60),
    };
    assert_eq!(press(back).await.position_ms, 0);
    let before = press(DesktopEvent::VolumeDown).await.volume;
    assert!(press(DesktopEvent::VolumeUp).await.volume > before);
}

/// Plays a track with lyrics, opens the full-screen player with F11 and lets it finish opening.
async fn open_full_screen(app: &mut App) {
    let with_lyrics = app.playback.queue.iter().position(|t| t.has_lyrics);
    send(
        app,
        Message::Player(PlayerCommand::JumpTo(with_lyrics.unwrap())),
    )
    .await;
    sync(app).await;
    send(
        app,
        key(
            keyboard::Key::Named(keyboard::key::Named::F11),
            keyboard::Modifiers::empty(),
        ),
    )
    .await;
    show(app).await;
    // Opened, the mouse resting since: the controls are still there.
    let opened = app.full_screen.as_ref().unwrap().opened;
    send(app, Message::Tick(opened + Duration::from_secs(1))).await;
}

/// Shows or hides "up next", and lets it finish sliding.
async fn show_up_next(app: &mut App, shown: bool) {
    send(app, Message::FullScreen(FsMsg::UpNext(shown))).await;
    let now = Instant::now() + Duration::from_secs(1);
    // The mouse moves meanwhile: the controls stay.
    app.full_screen.as_mut().unwrap().moved = now;
    send(app, Message::Tick(now)).await;
}

#[tokio::test]
async fn the_full_screen_player_builds_on_mock_data() {
    use keyboard::key::Named;
    use keyboard::{Key, Modifiers};
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    open_full_screen(&mut app).await;
    let animations = app.settings.appearance.animations;
    let fs = app.full_screen.as_ref().expect("F11 opens it");
    assert!(fs.os, "F11 also fills the screen");
    assert!(fs.covers(animations), "open, it is drawn alone");
    let track = app.playback.track.clone().unwrap();
    assert!(
        app.backdrops.get(&track.album.cover.md5).is_some(),
        "the blurred cover is made for the track"
    );
    assert!(matches!(&fs.backdrop, Layer::Blur(md5, _) if *md5 == track.album.cover.md5));

    // The window's own parts are hidden; the track and its controls show, "up next" not yet.
    let mut ui = simulate(&app);
    assert!(ui.find("Home").is_err(), "no sidebar");
    assert!(ui.find(track.album.title.as_str()).is_ok());
    assert!(!fs.up_next);
    assert!(ui.find("Next up").is_err(), "hidden until asked for");
    drop(ui);

    // The queue button shows it: every track after this one, not only a few.
    send(&mut app, Message::FullScreen(FsMsg::ToggleUpNext)).await;
    let fs = app.full_screen.as_ref().unwrap();
    assert!(
        fs.up_next && fs.up_next_shown(animations) < 1.0,
        "it slides in"
    );
    show_up_next(&mut app, true).await;
    assert_eq!(
        app.full_screen.as_ref().unwrap().up_next_shown(animations),
        1.0
    );
    let mut ui = simulate(&app);
    assert!(ui.find("Next up").is_ok());
    let next: Vec<_> = app.up_next(crate::ui::now_playing::UP_NEXT).collect();
    let start = app.playback.index.unwrap() + 1;
    assert_eq!(next.len(), app.playback.queue.len() - start);
    assert!(next.len() > 5, "the mock queue is long enough to tell");
    for (_, t) in &next {
        ui.find(crate::ui::widgets::ellipsize(&t.title, 28).as_str())
            .expect("listed in up next");
    }
    // A click on one plays it.
    let (index, first) = next[0];
    ui.click(crate::ui::widgets::ellipsize(&first.title, 28).as_str())
        .unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(messages.as_slice(), [Message::PlayFrom(TrackSource::Queue, i)] if *i == index),
        "{messages:?}"
    );

    // The lyrics, the current line in the middle.
    send(&mut app, Message::FullScreen(FsMsg::View(FsView::Lyrics))).await;
    let lyrics = app.lyrics[&track.id].get().unwrap().clone().unwrap();
    let third = &lyrics.synced[3];
    send(
        &mut app,
        Message::Backend(BackendEvent::Player(PlayerEvent::Position {
            position_ms: third.start_ms,
            duration_ms: 200_000,
        })),
    )
    .await;
    let mut ui = simulate(&app);
    let line = ui
        .find(third.text.as_str())
        .unwrap()
        .visible_bounds()
        .unwrap();
    // In the cover's place, in the middle of the window's width.
    let window = main_window_settings().size;
    let (side, top) = crate::ui::now_playing::placement(window);
    assert!(
        (line.center_y() - (top + side / 2.0)).abs() < 40.0,
        "{line:?} is not in the middle of the lyrics"
    );
    assert!(
        (line.center_x() - window.width / 2.0).abs() < 2.0,
        "{line:?} is not centred"
    );
    // A click on another line goes there.
    let fourth = &lyrics.synced[4];
    ui.click(fourth.text.as_str()).unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(messages.as_slice(), [Message::Player(PlayerCommand::Seek(ms))] if *ms == fourth.start_ms),
        "{messages:?}"
    );

    // The controls go when the mouse rests, and come back when it moves.
    let moved = app.full_screen.as_ref().unwrap().moved;
    send(&mut app, Message::Tick(moved + Duration::from_secs(5))).await;
    assert_eq!(app.full_screen.as_ref().unwrap().controls(animations), 0.0);
    let mut ui = simulate(&app);
    assert!(ui.find("Next up").is_err(), "hidden with the controls");
    drop(ui);
    // Unless the mouse rests on it.
    send(&mut app, Message::FullScreen(FsMsg::OverUpNext(true))).await;
    let mut ui = simulate(&app);
    assert!(ui.find("Next up").is_ok(), "the mouse is over it");
    drop(ui);
    send(&mut app, Message::FullScreen(FsMsg::OverUpNext(false))).await;
    let mut ui = simulate(&app);
    ui.point_at(iced::Point::new(400.0, 400.0));
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved {
        position: iced::Point::new(410.0, 400.0),
    })]);
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(messages
        .iter()
        .any(|m| matches!(m, Message::FullScreen(FsMsg::Motion))));
    send(&mut app, Message::FullScreen(FsMsg::Motion)).await;
    assert_eq!(app.full_screen.as_ref().unwrap().controls(animations), 1.0);

    // Esc hides "up next" first, then leaves, fading out.
    send(&mut app, key(Key::Named(Named::Escape), Modifiers::empty())).await;
    let fs = app.full_screen.as_ref().unwrap();
    assert!(!fs.up_next && fs.closing.is_none(), "only up next goes");
    assert!(!app.up_next_open);
    send(&mut app, key(Key::Named(Named::Escape), Modifiers::empty())).await;
    let fs = app.full_screen.as_ref().expect("still fading out");
    assert!(fs.closing.is_some() && !fs.os);
    send(
        &mut app,
        Message::Tick(Instant::now() + Duration::from_secs(1)),
    )
    .await;
    assert!(app.full_screen.is_none());

    // Opened from the player bar, an artist link closes it and goes there.
    send(&mut app, Message::FullScreen(FsMsg::Open(false))).await;
    assert!(!app.full_screen.as_ref().unwrap().os);
    assert!(!app.full_screen.as_ref().unwrap().up_next, "as it was left");
    send(&mut app, Message::FullScreen(FsMsg::ToggleUpNext)).await;
    let artist = track.artists[0].clone();
    send(&mut app, Message::Navigate(Route::Artist(artist.id))).await;
    assert!(app.full_screen.as_ref().unwrap().closing.is_some());
    assert_eq!(app.history.current(), &Route::Artist(artist.id));

    // Without animations, it comes and goes at once; "up next" is still out, as it was left.
    app.settings.appearance.animations = false;
    send(&mut app, key(Key::Named(Named::F11), Modifiers::empty())).await;
    assert!(app.full_screen.as_ref().unwrap().covers(false));
    assert!(app.full_screen.as_ref().unwrap().up_next);
    assert_eq!(app.full_screen.as_ref().unwrap().up_next_shown(false), 1.0);
    send(&mut app, key(Key::Named(Named::F11), Modifiers::empty())).await;
    assert!(app.full_screen.is_none());
}

#[tokio::test]
async fn the_full_screen_player_is_centred_at_any_size() {
    use crate::ui::now_playing::{placement, BELOW, SEEK_WIDTH, SIDE, TOP};
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    open_full_screen(&mut app).await;
    let track = app.playback.track.clone().unwrap();
    send(&mut app, Message::FullScreen(FsMsg::View(FsView::Lyrics))).await;
    let lyrics = app.lyrics[&track.id].get().unwrap().clone().unwrap();
    let current = 2;
    send(
        &mut app,
        Message::Backend(BackendEvent::Player(PlayerEvent::Position {
            position_ms: lyrics.synced[current].start_ms,
            duration_ms: 200_000,
        })),
    )
    .await;
    assert_eq!(app.current_lyric_line(), Some(current));
    send(&mut app, Message::FullScreen(FsMsg::View(FsView::Cover))).await;
    let png_dir = std::env::var_os("DEEZRUST_SNAPSHOTS").map(PathBuf::from);
    let theme = app.theme(app.main_window.unwrap());
    for size in [
        Size::new(900.0, 600.0),
        Size::new(1280.0, 720.0),
        Size::new(1920.0, 1080.0),
        Size::new(3840.0, 2160.0),
    ] {
        let name = format!("fullscreen-{}x{}", size.width, size.height);
        // The cover takes about half the height, and all of the column fits.
        let (side, top) = placement(size);
        let share = side / size.height;
        if size.height >= 720.0 {
            assert!((0.45..=0.55).contains(&share), "{name}: {share}");
        }
        assert!(top >= TOP && top + side + BELOW <= size.height, "{name}");
        if size.height >= 1080.0 {
            let below = size.height - top - side - BELOW;
            assert!((below - top).abs() <= 1.0, "{name}: centred, {top} {below}");
        }

        // The title is in the middle of the width, under the cover.
        let title = |app: &App| {
            let mut ui = simulate_at(app, size);
            let bounds = ui.find(track.title.as_str()).unwrap().visible_bounds();
            bounds.unwrap()
        };
        let snapshot = |app: &App, what: &str| {
            if let Some(dir) = &png_dir {
                let mut ui = simulate_at(app, size);
                ui.point_at(iced::Point::new(size.width / 2.0, size.height - 20.0));
                let snapshot = ui.snapshot(&theme).expect("the view draws");
                snapshot
                    .matches_image(dir.join(format!("{name}-{what}")))
                    .expect("the PNG is written");
            }
        };
        show_at(&mut app, size).await;
        let alone = title(&app);
        assert!(
            (alone.center_x() - size.width / 2.0).abs() < 1.0,
            "{name}: {alone:?}"
        );
        assert!(
            alone.y > top + side && alone.y < top + side + 60.0,
            "{name}: {alone:?}"
        );
        snapshot(&app, "cover");

        // "Up next" comes over the right side; the column does not move.
        show_up_next(&mut app, true).await;
        show_at(&mut app, size).await;
        assert_eq!(title(&app), alone, "{name}: the column moved");
        let mut ui = simulate_at(&app, size);
        let heading = ui.find("Next up").unwrap().visible_bounds().unwrap();
        assert!(heading.x > size.width - SIDE - 20.0, "{name}: {heading:?}");
        drop(ui);
        snapshot(&app, "next");

        // The lyrics take the cover's place, in the middle; the rest stays.
        send(&mut app, Message::FullScreen(FsMsg::View(FsView::Lyrics))).await;
        show_up_next(&mut app, false).await;
        assert_eq!(title(&app), alone, "{name}: the column moved");
        let mut ui = simulate_at(&app, size);
        let line = ui.find(lyrics.synced[current].text.as_str()).unwrap();
        let line = line.visible_bounds().unwrap();
        assert!(
            (line.center_x() - size.width / 2.0).abs() < 1.0,
            "{name}: {line:?}"
        );
        assert!(
            (line.center_y() - (top + side / 2.0)).abs() < 40.0,
            "{name}: {line:?}"
        );
        drop(ui);
        snapshot(&app, "lyrics");
        send(&mut app, Message::FullScreen(FsMsg::View(FsView::Cover))).await;
    }
    // The seek bar is bounded.
    assert!((600.0..=720.0).contains(&SEEK_WIDTH));
}

#[tokio::test]
async fn the_player_bar_cover_opens_the_full_screen_player() {
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Player(PlayerCommand::JumpTo(0))).await;
    sync(&mut app).await;
    let mut ui = simulate(&app);
    // The cover sits at the left of the player bar.
    let height = main_window_settings().size.height;
    ui.point_at(iced::Point::new(16.0 + 28.0, height - 44.0));
    ui.simulate(press(iced::mouse::Button::Left));
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(
            messages.as_slice(),
            [Message::FullScreen(FsMsg::Open(false))]
        ),
        "{messages:?}"
    );
}

#[tokio::test]
async fn the_account_menu_opens_readable_in_both_themes() {
    let png_dir = std::env::var_os("DEEZRUST_SNAPSHOTS").map(PathBuf::from);
    for (look, theme, _) in LOOKS {
        let mut settings = Settings {
            language: Language::French,
            ..Settings::default()
        };
        settings.appearance.theme = theme;
        let app = logged_in(settings).await;
        let fonts = theme::settings();
        let size = main_window_settings().size;
        let mut ui = Simulator::with_size(fonts, size, app.view(app.main_window.unwrap()));
        // The picture at the right of the top bar.
        ui.point_at(iced::Point::new(size.width - 44.0, 38.0));
        ui.simulate(press(iced::mouse::Button::Left));
        ui.find("Se déconnecter").expect("the account menu is open");
        ui.find("Réglages").expect("its entries");
        if let Some(dir) = &png_dir {
            ui.point_at(iced::Point::new(size.width - 140.0, 120.0));
            let snapshot = ui.snapshot(&app.theme(app.main_window.unwrap())).unwrap();
            snapshot
                .matches_image(dir.join(format!("{look}-account-menu")))
                .expect("the PNG is written");
        }
    }
}

fn titled(id: Id, title: &str) -> Track {
    Track {
        id,
        title: title.into(),
        ..Track::default()
    }
}

fn titles<'a>(tracks: &'a [Track], order: &[usize]) -> Vec<&'a str> {
    order.iter().map(|&i| tracks[i].title.as_str()).collect()
}

#[test]
fn sorting_ignores_case_and_accents_and_keeps_ties_in_order() {
    use dz_core::settings::{SortKey, SortOrder};
    let names = [
        "zèbre", "Été", "Abricot", "écho", "Same", "L'amour", "Etoile", "Lune", "same",
    ];
    let tracks: Vec<Track> = (0..).zip(names).map(|(id, t)| titled(id, t)).collect();
    let by_title = SortOrder::by(SortKey::Title);
    let order = sort::order(&tracks, by_title, "");
    assert_eq!(
        titles(&tracks, &order),
        ["Abricot", "écho", "Été", "Etoile", "L'amour", "Lune", "Same", "same", "zèbre"]
    );
    // Turned around, equal titles keep their order: the sort is stable.
    let order = sort::order(&tracks, by_title.flipped(), "");
    assert_eq!(
        titles(&tracks, &order),
        ["zèbre", "Same", "same", "Lune", "L'amour", "Etoile", "Été", "écho", "Abricot"]
    );
    // Deezer's order, both ways.
    let deezer = sort::order(&tracks, SortOrder::default(), "");
    assert_eq!(deezer, (0..names.len()).collect::<Vec<_>>());
    let reversed = sort::order(&tracks, SortOrder::default().flipped(), "");
    assert_eq!(reversed, (0..names.len()).rev().collect::<Vec<_>>());
    // The filter too ignores case and accents, and wants every word.
    let order = sort::order(&tracks, by_title, "ETE");
    assert_eq!(titles(&tracks, &order), ["Été"]);
    assert!(sort::order(&tracks, by_title, "lune zebre").is_empty());
}

#[test]
fn tracks_sort_by_date_added_newest_first_and_undated_last() {
    use dz_core::settings::{SortKey, SortOrder};
    let dated = |id, added_at, duration_secs| Track {
        added_at,
        duration_secs,
        ..titled(id, "t")
    };
    let tracks = [
        dated(0, Some(300), 200),
        dated(1, None, 100),
        dated(2, Some(900), 300),
        dated(3, Some(100), 150),
    ];
    let added = SortOrder::by(SortKey::Added);
    assert!(added.descending);
    assert_eq!(sort::order(&tracks, added, ""), [2, 0, 3, 1]);
    assert_eq!(sort::order(&tracks, added.flipped(), ""), [3, 0, 2, 1]);
    let duration = SortOrder::by(SortKey::Duration);
    assert_eq!(sort::order(&tracks, duration, ""), [1, 3, 0, 2]);
    assert_eq!(sort::order(&tracks, duration.flipped(), ""), [2, 0, 3, 1]);
}

#[tokio::test]
async fn choosing_an_order_again_turns_it_around_and_is_remembered() {
    use dz_core::settings::{SortKey, SortOrder};
    let mut app = logged_in(Settings::default()).await;
    assert_eq!(app.sort_order(SortList::Tracks), SortOrder::default());
    send(&mut app, Message::Sort(SortList::Tracks, SortKey::Title)).await;
    assert_eq!(
        app.sort_order(SortList::Tracks),
        SortOrder::by(SortKey::Title)
    );
    assert!(app.settings_dirty.is_some(), "saved with the settings");
    send(&mut app, Message::Sort(SortList::Tracks, SortKey::Title)).await;
    assert!(app.sort_order(SortList::Tracks).descending);
    send(&mut app, Message::FlipSort(SortList::Tracks)).await;
    assert!(!app.sort_order(SortList::Tracks).descending);
    send(&mut app, Message::Sort(SortList::Tracks, SortKey::Added)).await;
    assert!(app.sort_order(SortList::Tracks).descending, "newest first");
    // One order per kind of list, not per playlist.
    assert_eq!(app.sort_order(SortList::Albums), SortOrder::default());
    send(&mut app, Message::Sort(SortList::Albums, SortKey::Artist)).await;
    assert_eq!(app.settings.sorting.albums, SortOrder::by(SortKey::Artist));
    assert_eq!(app.settings.sorting.tracks, SortOrder::by(SortKey::Added));
}

#[tokio::test]
async fn a_sorted_playlist_plays_and_queues_in_the_order_shown() {
    use dz_core::settings::SortKey;
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Playlist(3_001))).await;
    send(&mut app, Message::Sort(SortList::Tracks, SortKey::Duration)).await;
    let source = TrackSource::Playlist(3_001);
    let shown = app.shown_tracks(&source).unwrap();
    let expected: Vec<Track> = shown
        .order
        .iter()
        .map(|&i| shown.tracks[i].clone())
        .collect();
    assert!(expected
        .windows(2)
        .all(|w| w[0].duration_secs <= w[1].duration_secs));
    assert_ne!(
        expected, shown.tracks,
        "the mock's order is not by duration"
    );

    // A row: the list as shown, from that row.
    send(&mut app, Message::PlayFrom(source.clone(), 3)).await;
    sync(&mut app).await;
    assert_eq!(app.playback.queue, expected);
    assert_eq!(app.playback.track.as_ref(), Some(&expected[3]));

    // The play button of the page, and adding the whole list to the queue.
    let play = Message::PlayCollection(Collection::Playlist(3_001), false);
    send(&mut app, play).await;
    sync(&mut app).await;
    assert_eq!(app.playback.queue, expected);
    assert_eq!(app.playback.track.as_ref(), Some(&expected[0]));
    let queued = app.source_tracks(&source).unwrap().into_owned();
    assert_eq!(queued, expected);

    // Shuffling still plays the whole list, from anywhere.
    let shuffle = Message::PlayCollection(Collection::Playlist(3_001), true);
    send(&mut app, shuffle).await;
    sync(&mut app).await;
    assert!(app.playback.shuffle);
    let mut ids: Vec<Id> = app.playback.queue.iter().map(|t| t.id).collect();
    let mut all: Vec<Id> = expected.iter().map(|t| t.id).collect();
    ids.sort_unstable();
    all.sort_unstable();
    assert_eq!(ids, all);
}

#[tokio::test]
async fn the_filter_keeps_matching_tracks_and_ctrl_f_goes_to_it() {
    use keyboard::{Key, Modifiers};
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Playlist(3_001))).await;
    let source = TrackSource::Playlist(3_001);
    let tracks = app.playlists[&3_001].get().unwrap().tracks.clone();
    let artist = tracks[2].artists[0].name.to_uppercase();
    send(
        &mut app,
        Message::FilterTracks(source.clone(), artist.clone()),
    )
    .await;
    assert_eq!(app.track_filter(&source), artist);
    let shown = app.shown_tracks(&source).unwrap();
    assert!(!shown.order.is_empty() && shown.order.len() < tracks.len());
    let wanted = sort::fold(&artist);
    for &i in shown.order.iter() {
        let t = &tracks[i];
        let text = sort::fold(&format!(
            "{} {} {}",
            t.title,
            t.artist_names(),
            t.album.title
        ));
        assert!(text.contains(&wanted), "{} kept", t.title);
    }
    // Rows play what is shown.
    let shown: Vec<Track> = shown.order.iter().map(|&i| tracks[i].clone()).collect();
    send(&mut app, Message::PlayFrom(source.clone(), 0)).await;
    sync(&mut app).await;
    assert_eq!(app.playback.queue, shown);
    // Another list has a filter of its own.
    assert_eq!(app.track_filter(&TrackSource::Favourites), "");
    let nothing = Message::FilterTracks(source.clone(), "zzz-nothing".into());
    send(&mut app, nothing).await;
    assert!(app.shown_tracks(&source).unwrap().order.is_empty());
    show(&mut app).await;
    let mut ui = simulate(&app);
    assert!(ui.find(app.i18n.t("filter.no_match_title")).is_ok());
    drop(ui);

    // Ctrl+F stays on the playlist (it focuses its filter); elsewhere it opens the search.
    send(&mut app, key(Key::Character("f".into()), Modifiers::CTRL)).await;
    assert_eq!(app.history.current(), &Route::Playlist(3_001));
    send(&mut app, Message::Navigate(Route::Album(2_000))).await;
    send(&mut app, key(Key::Character("f".into()), Modifiers::CTRL)).await;
    assert_eq!(app.history.current(), &Route::Search);
}

#[tokio::test]
async fn the_sort_menu_of_a_playlist_offers_its_orders() {
    use dz_core::settings::SortKey;
    let settings = Settings {
        language: Language::French,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    send(&mut app, Message::Navigate(Route::Playlist(3_001))).await;
    show(&mut app).await;
    let mut ui = simulate(&app);
    assert!(ui.find("Durée").is_err(), "closed at first");
    ui.click("Ordre de la playlist").expect("the sort pill");
    for label in ["Date d'ajout", "Artiste", "Album", "Durée", "Trier par"] {
        assert!(ui.find(label).is_ok(), "{label} offered");
    }
    ui.click("Durée").unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(
            messages.as_slice(),
            [Message::Sort(SortList::Tracks, SortKey::Duration)]
        ),
        "{messages:?}"
    );
}

#[tokio::test]
async fn the_library_sorts_by_name_count_and_release() {
    use dz_core::settings::SortKey;
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Albums)).await;
    send(&mut app, Message::Navigate(Route::Playlists)).await;
    let albums = app.library.albums.get().unwrap().clone();
    let playlists = app.library.playlists.get().unwrap().clone();
    assert!(albums.len() > 2 && playlists.len() > 2);
    // Recent first, as Deezer gives them.
    let order = app.shown_items(SortList::Albums, &albums);
    assert_eq!(*order, *(0..albums.len()).collect::<Vec<_>>());

    send(&mut app, Message::Sort(SortList::Albums, SortKey::Title)).await;
    let order = app.shown_items(SortList::Albums, &albums);
    let names: Vec<String> = order
        .iter()
        .map(|&i| sort::fold(&albums[i].title))
        .collect();
    assert!(names.windows(2).all(|w| w[0] <= w[1]), "{names:?}");

    send(&mut app, Message::Sort(SortList::Albums, SortKey::Release)).await;
    let order = app.shown_items(SortList::Albums, &albums);
    let dates: Vec<_> = order.iter().map(|&i| &albums[i].release_date).collect();
    let known = dates.iter().take_while(|d| d.is_some()).count();
    assert!(dates[known..].iter().all(|d| d.is_none()), "undated last");
    assert!(
        dates[..known].windows(2).all(|w| w[0] >= w[1]),
        "newest first"
    );

    send(
        &mut app,
        Message::Sort(SortList::Playlists, SortKey::Tracks),
    )
    .await;
    let order = app.shown_items(SortList::Playlists, &playlists);
    let counts: Vec<u32> = order.iter().map(|&i| playlists[i].track_count).collect();
    assert!(counts.windows(2).all(|w| w[0] >= w[1]), "{counts:?}");
    // The page shows them so.
    show(&mut app).await;
    let mut ui = simulate(&app);
    assert!(ui.find(app.i18n.t("sort.track_count")).is_ok());
}

#[tokio::test]
async fn favourites_sort_by_when_they_were_loved() {
    use dz_core::settings::SortKey;
    let mut app = logged_in(Settings::default()).await;
    send(&mut app, Message::Navigate(Route::Favourites)).await;
    send(
        &mut app,
        Message::Sort(SortList::Favourites, SortKey::Added),
    )
    .await;
    let shown = app.shown_tracks(&TrackSource::Favourites).unwrap();
    let dates: Vec<Option<u64>> = shown
        .order
        .iter()
        .map(|&i| shown.tracks[i].added_at)
        .collect();
    assert!(dates.iter().all(Option::is_some));
    assert!(dates.windows(2).all(|w| w[0] >= w[1]), "{dates:?}");
    let first = shown.tracks[shown.order[0]].clone();
    send(&mut app, Message::PlayFrom(TrackSource::Favourites, 0)).await;
    sync(&mut app).await;
    assert_eq!(app.playback.track, Some(first));
}

#[test]
fn orders_survive_a_round_trip_and_old_files_keep_deezer_order() {
    use dz_core::settings::{SortKey, SortOrder};
    let old = r##"{"appearance":{"theme":"Light","accent":"#14B8A6"},"audio":{"volume":0.5}}"##;
    let settings: Settings = serde_json::from_str(old).unwrap();
    let app = new_app(settings);
    for list in [
        SortList::Tracks,
        SortList::Favourites,
        SortList::Playlists,
        SortList::Albums,
        SortList::Artists,
        SortList::Podcasts,
    ] {
        assert_eq!(app.sort_order(list), SortOrder::default(), "{list:?}");
    }
    let mut settings = app.settings.clone();
    settings.sorting.tracks = SortOrder::by(SortKey::Added);
    settings.sorting.playlists = SortOrder::by(SortKey::Title).flipped();
    let json = serde_json::to_string(&settings).unwrap();
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
    assert_eq!(
        new_app(back).sort_order(SortList::Playlists),
        SortOrder::by(SortKey::Title).flipped()
    );
}

fn palette(msg: PaletteMsg) -> Message {
    Message::CommandPalette(msg)
}

/// Opens the command palette with Ctrl+K and lets it finish appearing.
async fn open_palette(app: &mut App) {
    use keyboard::{Key, Modifiers};
    send(app, key(Key::Character("k".into()), Modifiers::CTRL)).await;
    assert!(app.command_palette.is_open());
    send(app, Message::Tick(Instant::now() + Duration::from_secs(1))).await;
}

/// Types `query` in the palette; Deezer is asked once it rests.
async fn type_in_palette(app: &mut App, query: &str) {
    send(app, palette(PaletteMsg::Query(query.into()))).await;
}

fn palette_index(app: &App, wanted: impl Fn(&command_palette::Entry) -> bool) -> usize {
    let entries = command_palette::entries(app);
    entries
        .iter()
        .position(wanted)
        .expect("the palette offers it")
}

#[tokio::test]
async fn the_command_palette_opens_closes_and_keeps_the_keys() {
    use keyboard::{key::Named, Key, Modifiers};
    let mut app = logged_in(Settings::default()).await;
    let none = Modifiers::empty();
    open_palette(&mut app).await;

    // Space is for its field, not for the player.
    let playing = app.playback.playing;
    send(&mut app, key(Key::Named(Named::Space), none)).await;
    sync(&mut app).await;
    assert_eq!(app.playback.playing, playing);

    // Esc closes it; it fades out, then goes.
    send(&mut app, key(Key::Named(Named::Escape), none)).await;
    assert!(!app.command_palette.is_open());
    assert!(app.command_palette.shown.is_some());
    send(
        &mut app,
        Message::Tick(Instant::now() + Duration::from_secs(1)),
    )
    .await;
    assert!(app.command_palette.shown.is_none());

    // Ctrl+P opens it too, and Ctrl+K again closes it.
    send(&mut app, key(Key::Character("p".into()), Modifiers::CTRL)).await;
    assert!(app.command_palette.is_open());
    send(&mut app, key(Key::Character("k".into()), Modifiers::CTRL)).await;
    assert!(!app.command_palette.is_open());

    // A click outside closes it, a click on an entry runs that entry.
    open_palette(&mut app).await;
    let size = main_window_settings().size;
    let mut ui = simulate(&app);
    ui.point_at(iced::Point::new(40.0, size.height - 40.0));
    ui.simulate(press(iced::mouse::Button::Left));
    let messages: Vec<_> = ui
        .into_messages()
        .filter(|m| !matches!(m, Message::WantPicture(..)))
        .collect();
    assert!(
        matches!(messages[..], [Message::CommandPalette(PaletteMsg::Close)]),
        "{messages:?}"
    );
    let mut ui = simulate(&app);
    ui.click(app.i18n.t("command.play_pause"))
        .expect("the first suggestion");
    let messages: Vec<_> = ui
        .into_messages()
        .filter(|m| !matches!(m, Message::WantPicture(..)))
        .collect();
    assert!(
        matches!(
            messages[..],
            [Message::CommandPalette(PaletteMsg::Click(0))]
        ),
        "{messages:?}"
    );

    // Without animations it goes at once.
    send(&mut app, palette(PaletteMsg::Close)).await;
    app.settings.appearance.animations = false;
    send(&mut app, palette(PaletteMsg::Toggle)).await;
    send(&mut app, palette(PaletteMsg::Close)).await;
    assert!(app.command_palette.shown.is_none());
}

#[tokio::test]
async fn the_command_palette_ranks_what_is_typed_and_enter_runs_it() {
    use keyboard::{key::Named, Key, Modifiers};
    let mut settings = Settings {
        language: Language::French,
        ..Settings::default()
    };
    settings.appearance.theme = ThemePreset::Dark;
    let mut app = logged_in(settings).await;
    let enter = || key(Key::Named(Named::Enter), Modifiers::empty());

    // A page.
    open_palette(&mut app).await;
    type_in_palette(&mut app, "histo").await;
    let first = command_palette::entries(&app).remove(0);
    assert_eq!(first.command, Command::Go(Route::History));
    assert_eq!(first.label, "Historique");
    send(&mut app, enter()).await;
    assert!(!app.command_palette.is_open());
    assert_eq!(app.history.current(), &Route::History);

    // A quick setting, accents and case aside.
    open_palette(&mut app).await;
    type_in_palette(&mut app, "THEME oled").await;
    let first = command_palette::entries(&app).remove(0);
    assert_eq!(first.command, Command::Theme(ThemePreset::Oled));
    send(&mut app, enter()).await;
    assert_eq!(app.settings.appearance.theme, ThemePreset::Oled);

    // A settings tab: the settings, on that tab.
    open_palette(&mut app).await;
    type_in_palette(&mut app, "réglages discord").await;
    let first = command_palette::entries(&app).remove(0);
    assert_eq!(first.command, Command::Section(SettingsSection::Discord));
    send(&mut app, enter()).await;
    assert_eq!(app.history.current(), &Route::Settings);
    assert_eq!(app.settings_section, SettingsSection::Discord);

    // An action of the player.
    send(&mut app, Message::Player(PlayerCommand::TogglePause)).await;
    sync(&mut app).await;
    assert_eq!(app.playback.index, Some(0));
    open_palette(&mut app).await;
    type_in_palette(&mut app, "suivant").await;
    let first = command_palette::entries(&app).remove(0);
    assert_eq!(first.command, Command::Act(Act::Next));
    assert_eq!(first.shortcut, Some("Ctrl+→"));
    send(&mut app, enter()).await;
    sync(&mut app).await;
    assert_eq!(app.playback.index, Some(1));

    // One of the user's playlists: Enter opens it, Shift+Enter plays it.
    let playlist = app.library.playlists.get().unwrap()[0].clone();
    for play in [false, true] {
        open_palette(&mut app).await;
        type_in_palette(&mut app, &playlist.title).await;
        let index = palette_index(&app, |e| {
            e.group == Group::Playlists
                && matches!(&e.command, Command::Playlist(p) if p.id == playlist.id)
        });
        app.command_palette.shown.as_mut().unwrap().selected = index;
        let modifiers = if play {
            Modifiers::SHIFT
        } else {
            Modifiers::empty()
        };
        send(&mut app, key(Key::Named(Named::Enter), modifiers)).await;
        sync(&mut app).await;
    }
    assert_eq!(app.history.current(), &Route::Playlist(playlist.id));
    let tracks = app.backend.playlist(playlist.id).await.unwrap().tracks;
    let ids = |tracks: &[Track]| tracks.iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(ids(&app.playback.queue), ids(&tracks));

    // What was run comes back first, with nothing typed.
    open_palette(&mut app).await;
    let entries = command_palette::entries(&app);
    assert_eq!(entries[0].group, Group::Recent);
    assert!(matches!(&entries[0].command, Command::Playlist(p) if p.id == playlist.id));
    assert!(entries.iter().any(|e| e.group == Group::Suggestions));
    let recent = entries.iter().filter(|e| e.group == Group::Recent).count();
    assert_eq!(recent, 5, "the five last, each once");
}

#[tokio::test]
async fn the_command_palette_selection_wraps_and_tab_changes_group() {
    use keyboard::{key::Named, Key, Modifiers};
    let mut app = logged_in(Settings::default()).await;
    let none = Modifiers::empty();
    let selected = |app: &App| app.command_palette.shown.as_ref().unwrap().selected;

    // Something run once: "recent" then "suggestions".
    open_palette(&mut app).await;
    type_in_palette(&mut app, "albums").await;
    send(&mut app, key(Key::Named(Named::Enter), none)).await;
    open_palette(&mut app).await;
    let entries = command_palette::entries(&app);
    let groups: Vec<_> = entries.iter().map(|e| e.group).collect();
    assert_eq!(groups[0], Group::Recent);
    assert!(groups[1..].iter().all(|g| *g == Group::Suggestions));
    let last = entries.len() - 1;

    assert_eq!(selected(&app), 0);
    send(&mut app, key(Key::Named(Named::ArrowUp), none)).await;
    assert_eq!(selected(&app), last);
    send(&mut app, key(Key::Named(Named::ArrowDown), none)).await;
    assert_eq!(selected(&app), 0);
    send(&mut app, key(Key::Named(Named::ArrowDown), none)).await;
    assert_eq!(selected(&app), 1);

    send(&mut app, key(Key::Named(Named::Tab), none)).await;
    assert_eq!(selected(&app), 0, "round to the first group");
    send(&mut app, key(Key::Named(Named::Tab), none)).await;
    assert_eq!(selected(&app), 1);
    send(&mut app, key(Key::Named(Named::Tab), Modifiers::SHIFT)).await;
    assert_eq!(selected(&app), 0);

    // Typing starts from the top again.
    send(&mut app, key(Key::Named(Named::ArrowDown), none)).await;
    type_in_palette(&mut app, "a").await;
    assert_eq!(selected(&app), 0);
}

#[tokio::test]
async fn the_command_palette_asks_deezer_once_typing_rests() {
    use keyboard::{key::Named, Key, Modifiers};
    let mut app = logged_in(Settings::default()).await;
    open_palette(&mut app).await;
    let deezer = |app: &App| app.command_palette.shown.as_ref().unwrap().deezer.clone();

    // One letter is not enough to ask.
    let short = app.update(palette(PaletteMsg::Query("l".into())));
    settle(&mut app, short).await;
    assert!(deezer(&app).is_none());

    // Typed quickly: nothing is asked until it rests, then only the last query is.
    let typed: Vec<_> = ["lu", "lun", "lune"]
        .into_iter()
        .map(|q| app.update(palette(PaletteMsg::Query(q.into()))))
        .collect();
    assert!(deezer(&app).is_none());
    let older = app.command_palette.generation - 1;
    let stale = app.update(palette(PaletteMsg::Fire(older)));
    assert!(
        task::into_stream(stale).is_none(),
        "an older query is dropped"
    );
    settle(&mut app, Task::batch(typed)).await;
    let (query, found) = deezer(&app).expect("Deezer was asked");
    assert_eq!(query, "lune");
    let found = found.get().expect("Deezer answered").clone();
    assert!(!found.tracks.is_empty());

    // Its tracks come last, and Enter plays one.
    let entries = command_palette::entries(&app);
    assert_eq!(entries.last().unwrap().group, Group::Deezer);
    let index = palette_index(&app, |e| matches!(e.command, Command::Track(_)));
    let Command::Track(track) = &entries[index].command else {
        unreachable!()
    };
    app.command_palette.shown.as_mut().unwrap().selected = index;
    send(&mut app, key(Key::Named(Named::Enter), Modifiers::empty())).await;
    sync(&mut app).await;
    assert_eq!(app.playback.track.as_ref().map(|t| t.id), Some(track.id));

    // An answer to an older query is dropped.
    open_palette(&mut app).await;
    let generation = app.command_palette.generation;
    type_in_palette(&mut app, "zzzz").await;
    send(
        &mut app,
        palette(PaletteMsg::Found(generation, Box::new(Ok(found.clone())))),
    )
    .await;
    let (query, _) = deezer(&app).unwrap();
    assert_eq!(query, "zzzz");
    assert!(!command_palette::entries(&app)
        .iter()
        .any(|e| e.group == Group::Deezer));
}

/// `DEEZRUST_SNAPSHOTS=<dir> cargo test -p deezrust the_command_palette_draws` writes these.
#[tokio::test]
async fn the_command_palette_draws_over_the_window() {
    let mut screens = Screens::new().await;
    for (look, theme, language) in [LOOKS[0], LOOKS[1]] {
        let mut settings = Settings {
            language,
            ..Settings::default()
        };
        settings.appearance.theme = theme;
        let mut app = logged_in(settings).await;
        send(&mut app, Message::Player(PlayerCommand::TogglePause)).await;
        sync(&mut app).await;

        // Appearing: drawn half there.
        let _open = app.update(palette(PaletteMsg::Toggle));
        let half = Instant::now() + Duration::from_millis(40);
        send(&mut app, Message::Tick(half)).await;
        screens.draw(&app, &format!("{look}-palette-opening"));

        send(
            &mut app,
            Message::Tick(Instant::now() + Duration::from_secs(1)),
        )
        .await;
        show(&mut app).await;
        screens.draw(&app, &format!("{look}-palette-start"));
        type_in_palette(&mut app, "lune").await;
        show(&mut app).await;
        screens.draw(&app, &format!("{look}-palette-lune"));
        type_in_palette(&mut app, "re").await;
        show(&mut app).await;
        screens.draw(&app, &format!("{look}-palette-re"));
        type_in_palette(&mut app, "zzzz").await;
        screens.draw(&app, &format!("{look}-palette-nothing"));
    }
}

/// A `side` × `side` cover painted by `paint(x, y)`.
fn cover_of(side: u32, paint: impl Fn(u32, u32) -> [u8; 3]) -> crate::backend::RgbaImage {
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let [r, g, b] = paint(x, y);
            pixels.extend([r, g, b, 255]);
        }
    }
    crate::backend::RgbaImage {
        width: side,
        height: side,
        pixels,
    }
}

fn vibrant_of(image: &crate::backend::RgbaImage) -> Option<Color> {
    crate::ui::accent::vibrant(image.width, image.height, &image.pixels)
}

#[test]
fn a_red_cover_gives_a_red_accent() {
    // Red, darker toward the bottom, with a black frame.
    let red = cover_of(300, |x, y| {
        if x < 20 || y < 20 || x >= 280 || y >= 280 {
            [5, 5, 5]
        } else {
            [(230 - y / 3) as u8, 30, 40]
        }
    });
    let c = vibrant_of(&red).expect("a colour");
    assert!(c.r > 0.6 && c.r > c.g + 0.3 && c.r > c.b + 0.3, "{c:?}");
}

#[test]
fn a_vivid_patch_wins_over_a_grey_cover() {
    // Three quarters grey, one quarter blue: the blue, not a grey, is the accent.
    let cover = cover_of(128, |x, _| {
        if x < 96 {
            [120, 120, 124]
        } else {
            [30, 90, 220]
        }
    });
    let c = vibrant_of(&cover).expect("a colour");
    assert!(c.b > c.r + 0.25 && c.b > c.g, "{c:?}");
}

#[test]
fn grey_black_and_white_covers_have_no_colour() {
    let greys = cover_of(64, |x, y| {
        let v = (40 + (x + y) * 2).min(250) as u8;
        [v, v, v.saturating_add(3)]
    });
    let black = cover_of(64, |_, _| [8, 6, 10]);
    let white = cover_of(64, |_, _| [250, 248, 245]);
    // A speck of colour (a logo, one percent of the cover) does not make it colourful.
    let speck = cover_of(100, |x, y| {
        if x < 10 && y < 10 {
            [220, 30, 30]
        } else {
            [90, 90, 90]
        }
    });
    for (name, cover) in [
        ("greys", greys),
        ("black", black),
        ("white", white),
        ("speck", speck),
    ] {
        assert_eq!(vibrant_of(&cover), None, "{name}");
    }
    let empty = crate::backend::RgbaImage {
        width: 0,
        height: 0,
        pixels: Vec::new(),
    };
    assert_eq!(vibrant_of(&empty), None);
}

/// Whatever the cover, its accent reads at 3:1 on the window, the panels and the cards of
/// every theme, dark and light; and the palette keeps it as it is (its hue stays the cover's).
#[test]
fn dynamic_accents_read_on_every_theme() {
    use crate::ui::accent::{fit, MARK_CONTRAST};
    let flat = |rgb: [u8; 3]| cover_of(32, move |_, _| rgb);
    let covers = [
        flat([250, 230, 40]),  // yellow: too light for Clair
        flat([20, 30, 110]),   // navy: too dark for the dark themes
        flat([210, 30, 40]),   // red
        flat([250, 170, 200]), // pink
        flat([20, 90, 40]),    // forest green
        flat([0, 200, 220]),   // cyan
    ];
    for cover in &covers {
        let color = vibrant_of(cover).expect("a colour");
        for preset in palette::ALL {
            let fitted = fit(color, preset);
            for ground in [preset.bg, preset.surface, preset.card] {
                let c = theme::contrast(fitted, ground);
                assert!(c >= MARK_CONTRAST, "{color:?} on {}: {c:.2}", preset.name);
            }
            assert_eq!(Pal::new(preset, fitted).accent, fitted, "{}", preset.name);
        }
    }
}

/// Plays `md5`'s cover from now on, without letting the tasks run: they are returned.
fn play_cover(app: &mut App, md5: &str) -> Task<Message> {
    let mut track = app.playback.track.clone().expect("a track is playing");
    track.id += 7_777;
    track.album.cover = dz_core::Picture {
        md5: md5.into(),
        kind: "cover".into(),
    };
    app.update(Message::Backend(BackendEvent::Player(
        PlayerEvent::TrackChanged(Some(Box::new(track))),
    )))
}

#[tokio::test]
async fn the_accent_fades_to_the_next_cover_once_it_is_known() {
    let mut app = logged_in(Settings::default()).await;
    let first = app.playback.track.as_ref().unwrap().album.cover.md5.clone();
    assert!(app.dynamic_accent.known(&first).flatten().is_some());
    let old = app.accent();
    assert!(!app.dynamic_accent.fading());

    // While the next cover loads, the accent stays.
    let loading = play_cover(&mut app, "accent-next-cover");
    assert_eq!(app.accent(), old);
    settle(&mut app, loading).await;
    let new = app.dynamic_accent.known("accent-next-cover").flatten();
    assert!(new.is_some(), "the cover was looked at");
    // Known: it fades, from where it was.
    assert!(app.dynamic_accent.fading());
    assert_eq!(app.accent(), old);
    let start = Instant::now();
    send(&mut app, Message::Tick(start + crate::ui::accent::FADE / 2)).await;
    let half = app.accent();
    assert_ne!(half, old);
    send(&mut app, Message::Tick(start + crate::ui::accent::FADE * 2)).await;
    assert!(!app.dynamic_accent.fading());
    let end = app.accent();
    assert_ne!(end, old);
    assert_ne!(half, end);
    assert_eq!(end, crate::ui::accent::fit(new.unwrap(), app.preset()));

    // Back to the first cover: known already, it fades at once, without looking again.
    let back = play_cover(&mut app, &first);
    assert!(app.dynamic_accent.fading());
    settle(&mut app, back).await;
    send(
        &mut app,
        // The clock is ahead already: the last tick was in the future.
        Message::Tick(Instant::now() + crate::ui::accent::FADE * 10),
    )
    .await;
    assert!(!app.dynamic_accent.fading());
    assert_eq!(app.accent(), old);
}

#[tokio::test]
async fn a_dull_cover_gives_the_chosen_accent() {
    let mut app = logged_in(Settings::default()).await;
    let chosen = theme::parse_hex(&app.settings.appearance.accent).unwrap();
    assert_ne!(app.accent(), chosen);
    // The picture never comes: the cover's colour is told instead.
    drop(play_cover(&mut app, "accent-grey-cover"));
    send(
        &mut app,
        Message::AccentExtracted("accent-grey-cover".into(), None),
    )
    .await;
    send(
        &mut app,
        Message::Tick(Instant::now() + crate::ui::accent::FADE * 2),
    )
    .await;
    assert_eq!(app.accent(), chosen);
}

#[tokio::test]
async fn without_animations_the_accent_changes_at_once() {
    let mut settings = Settings::default();
    settings.appearance.animations = false;
    let mut app = logged_in(settings).await;
    let old = app.accent();
    let next = play_cover(&mut app, "accent-next-cover");
    settle(&mut app, next).await;
    assert!(!app.dynamic_accent.fading());
    assert_ne!(app.accent(), old);
}

#[tokio::test]
async fn turning_the_dynamic_accent_on_shows_the_cover_at_once() {
    let mut settings = Settings::default();
    settings.appearance.dynamic_accent = false;
    let mut app = logged_in(settings).await;
    let chosen = theme::parse_hex(&app.settings.appearance.accent).unwrap();
    assert_eq!(app.accent(), chosen);
    send(
        &mut app,
        Message::Settings(SettingsMsg::DynamicAccent(true)),
    )
    .await;
    assert!(!app.dynamic_accent.fading());
    assert_ne!(app.accent(), chosen);
    // The Appearance page shows it at work.
    send(&mut app, Message::Navigate(Route::Settings)).await;
    send(
        &mut app,
        Message::SettingsSection(SettingsSection::Appearance),
    )
    .await;
    let mut ui = simulate(&app);
    ui.find(theme::to_hex(app.accent()).as_str())
        .expect("the preview line shows the accent");
}

#[test]
fn the_dynamic_accent_setting_round_trips() {
    let mut s = Settings::default();
    assert!(s.appearance.dynamic_accent, "on by default");
    s.appearance.dynamic_accent = false;
    let json = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), s);
    assert_eq!(Settings::import(&s.export(), &Settings::default()), Ok(s));
    // Files from before it keep loading, with it on.
    let old: Settings = serde_json::from_str(r##"{"appearance":{"accent":"#14B8A6"}}"##).unwrap();
    assert!(old.appearance.dynamic_accent);
}

/// The listening stats of an app, for every period.
async fn stats_report(app: &App, period: crate::stats::Period) -> crate::stats::Report {
    app.stats.recorder.clone().report(period).await.unwrap()
}

fn listened(
    listening: &mut crate::stats::listening::Listening,
    from: u64,
    to: u64,
) -> Vec<crate::stats::listening::Note> {
    let mut notes = Vec::new();
    let mut at = from;
    while at <= to {
        notes.extend(listening.position(at, 0, 1_000));
        at += 250;
    }
    notes
}

#[test]
fn a_track_counts_after_30_seconds_or_half_of_it() {
    use crate::stats::listening::{counts, Listening, Note};
    assert!(!counts(29_999, 180_000));
    assert!(counts(30_000, 180_000));
    // Short tracks: half of them is enough, before 30 s.
    assert!(counts(20_000, 40_000));
    assert!(!counts(19_999, 40_000));
    assert!(counts(30_000, 0));
    assert!(!counts(29_000, 0));

    let long = Track {
        id: 1,
        title: "Long".into(),
        duration_secs: 180,
        ..Track::default()
    };
    let short = Track {
        id: 2,
        title: "Short".into(),
        duration_secs: 40,
        ..Track::default()
    };
    let mut listening = Listening::default();
    assert!(listening.start(&long, "album", false, 1_000).is_empty());
    // 29.75 s heard: not yet.
    assert!(listened(&mut listening, 0, 29_750).is_empty());
    // A seek forward is not listening.
    assert!(listening.position(120_000, 0, 1_000).is_empty());
    assert!(
        listening.position(120_250, 0, 1_000).len() == 1,
        "the 30th second counts"
    );
    let notes = listened(&mut listening, 120_500, 135_000);
    assert!(
        notes.iter().all(|n| matches!(n, Note::Heard { .. })),
        "{notes:?}"
    );
    // Paused, the position moving is not listening either.
    listening.playing(false);
    assert!(listening.position(170_000, 0, 1_000).is_empty());
    listening.playing(true);

    // The next track: what was heard of the first is written down.
    let notes = listening.start(&short, "album", false, 2_000);
    let Some(Note::Heard {
        track_id, seconds, ..
    }) = notes.last()
    else {
        panic!("{notes:?}");
    };
    assert_eq!((*track_id, *seconds), (1, 44));
    // Half of a 40 s track counts at 20 s.
    assert!(listened(&mut listening, 0, 19_750).is_empty());
    let notes = listening.position(20_000, 40_000, 2_000);
    let [Note::Play(play)] = notes.as_slice() else {
        panic!("{notes:?}");
    };
    assert_eq!((play.track_id, play.seconds, play.ts), (2, 20, 2_000));

    // Left after 10 s: a skip.
    listening.start(&long, "flow", false, 3_000);
    listened(&mut listening, 0, 10_000);
    let notes = listening.finish();
    let [Note::Skip(skip)] = notes.as_slice() else {
        panic!("{notes:?}");
    };
    assert_eq!((skip.track_id, skip.seconds), (1, 10));
    // Nothing heard: neither.
    listening.start(&long, "flow", false, 4_000);
    assert!(listening.finish().is_empty());
}

/// A play of `track` written straight into a store, `days_ago` days before `now` at `hour`.
fn stat_play(
    track_id: u64,
    artist: u64,
    album: u64,
    day: i64,
    hour: i64,
    seconds: u32,
) -> crate::stats::store::Play {
    crate::stats::store::Play {
        ts: day * crate::stats::calendar::DAY + hour * 3_600,
        track_id,
        title: format!("Track {track_id}"),
        artist_id: artist,
        artist_name: format!("Artist {artist}"),
        artist_picture: format!("artist{artist}"),
        album_id: album,
        album_title: format!("Album {album}"),
        cover_md5: format!("cover{album}"),
        duration_secs: 200,
        seconds,
        source: "album".into(),
        offline: false,
    }
}

#[test]
fn stats_add_up_per_period() {
    use crate::stats::calendar::days_from_civil;
    use crate::stats::store::{self, insert_play, insert_skip, Skip};
    use crate::stats::{Bucket, Period};
    let conn = store::open_in_memory().unwrap();
    // Thursday 17 December 2026, 15:00 on the computer's clock.
    let today = days_from_civil(2026, 12, 17);
    let now = today * crate::stats::calendar::DAY + 15 * 3_600;
    let plays = [
        // Today: track 1 three times, track 2 once.
        stat_play(1, 10, 100, today, 9, 180),
        stat_play(1, 10, 100, today, 9, 200),
        stat_play(1, 10, 100, today, 21, 120),
        stat_play(2, 20, 200, today, 10, 60),
        // 10 days ago: in 30 days and this year, not in 7 days.
        stat_play(3, 20, 200, today - 10, 8, 600),
        stat_play(3, 20, 200, today - 10, 8, 600),
        // March: this year only.
        stat_play(4, 30, 300, days_from_civil(2026, 3, 2), 12, 3_000),
        // Last year: only in "all".
        stat_play(5, 40, 400, days_from_civil(2025, 7, 14), 18, 240),
        // Tomorrow (a clock that went back): nowhere yet.
        stat_play(6, 50, 500, today + 1, 1, 100),
    ];
    for play in &plays {
        // The plays were recorded at UTC+1: their local time is an hour later.
        let utc = crate::stats::store::Play {
            ts: play.ts - 3_600,
            ..play.clone()
        };
        insert_play(&conn, &utc, 3_600).unwrap();
    }
    let skip = Skip {
        ts: today * crate::stats::calendar::DAY,
        track_id: 9,
        seconds: 5,
    };
    insert_skip(&conn, &skip, 0).unwrap();

    let week = store::report(&conn, Period::Week, now).unwrap();
    assert_eq!(
        (week.plays, week.skips, week.tracks, week.artists),
        (4, 1, 2, 2)
    );
    assert_eq!(week.seconds, 560);
    assert_eq!(week.busiest_day, Some((today, 560)));
    assert_eq!(week.top_tracks[0].id, 1);
    assert_eq!(week.track_plays, vec![3, 1]);
    assert_eq!(week.top_tracks[0].artists[0].name, "Artist 10");
    assert_eq!(week.top_artists[0].artist.id, 10);
    assert_eq!(week.top_artists[0].plays, 3);
    assert_eq!(week.top_albums[0].album.cover.md5, "cover100");
    assert_eq!(week.chart.len(), 7);
    assert_eq!(week.chart[6].bucket, Bucket::Day(today));
    assert_eq!(week.chart[6].seconds, 560);
    // Thursday 9:00, 21:00 and 10:00.
    assert_eq!(week.hours[3][9], 380);
    assert_eq!(week.hours[3][21], 120);
    assert_eq!(week.hours[3][10], 60);

    let month = store::report(&conn, Period::Month, now).unwrap();
    assert_eq!((month.plays, month.tracks, month.artists), (6, 3, 2));
    assert_eq!(month.chart.len(), 30);
    assert_eq!(month.busiest_day, Some((today - 10, 1_200)));
    // Artist 20: 3 plays, artist 10 too but listened less.
    assert_eq!(month.top_artists[0].artist.id, 20);
    assert_eq!(month.top_tracks[0].id, 1);

    let year = store::report(&conn, Period::Year, now).unwrap();
    assert_eq!(year.plays, 7);
    assert_eq!(year.chart.len(), 12);
    assert_eq!(
        year.chart[2],
        crate::stats::store::Bar {
            bucket: Bucket::Month {
                year: 2026,
                month: 3
            },
            seconds: 3_000
        }
    );
    assert_eq!(year.chart[11].seconds, 560 + 1_200);

    let all = store::report(&conn, Period::All, now).unwrap();
    assert_eq!((all.plays, all.tracks, all.artists), (8, 5, 4));
    // From July 2025 to December 2026.
    assert_eq!(all.chart.len(), 18);
    assert_eq!(
        all.chart[0].bucket,
        Bucket::Month {
            year: 2025,
            month: 7
        }
    );
    assert!(all.ever);
}

#[test]
fn the_stats_file_is_made_in_an_empty_folder_and_kept() {
    use crate::stats::store;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("not-yet").join(store::FILE_NAME);
    {
        let conn = store::open(&path).unwrap();
        assert_eq!(store::version(&conn).unwrap(), store::SCHEMA_VERSION);
        let empty = store::report(&conn, crate::stats::Period::All, 1_000_000).unwrap();
        assert!(!empty.ever);
        assert_eq!((empty.plays, empty.chart.len()), (0, 1));
        store::insert_play(&conn, &stat_play(1, 1, 1, 10, 0, 60), 0).unwrap();
    }
    assert!(path.exists());
    // Opened again (the schema is not made twice), what was written is there.
    let conn = store::open(&path).unwrap();
    let report = store::report(
        &conn,
        crate::stats::Period::All,
        11 * crate::stats::calendar::DAY,
    )
    .unwrap();
    assert_eq!(report.plays, 1);
    let journal: String = conn
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(journal.to_lowercase(), "wal");
}

#[test]
fn stats_export_as_csv() {
    use crate::stats::store;
    let conn = store::open_in_memory().unwrap();
    let mut play = stat_play(7, 8, 9, 20_804, 9, 95);
    play.title = "Hello, \"World\"".into();
    play.offline = true;
    store::insert_play(&conn, &play, 3_600).unwrap();
    store::insert_play(&conn, &stat_play(1, 2, 3, 20_800, 0, 31), 0).unwrap();
    let csv = store::csv(&conn).unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(
        lines[0],
        "played_at_utc,played_at_local,track_id,title,artist_id,artist,album_id,album,cover_md5,\
         seconds_listened,duration,source,offline"
    );
    // Oldest first.
    assert_eq!(
        lines[1],
        "2026-12-13T00:00:00Z,2026-12-13T00:00:00,1,Track 1,2,Artist 2,3,Album 3,cover3,31,200,\
         album,false"
    );
    assert_eq!(
        lines[2],
        "2026-12-17T09:00:00Z,2026-12-17T10:00:00,7,\"Hello, \"\"World\"\"\",8,Artist 8,9,Album 9,\
         cover9,95,200,album,true"
    );
    assert_eq!(lines.len(), 3);
}

#[tokio::test]
async fn listening_is_recorded_then_cleared_after_asking() {
    use crate::stats::{Period, StatsMsg};
    let mut app = logged_in(Settings::default()).await;
    let album = app.playback.queue.clone();
    assert!(album.len() >= 3);
    let event = |e: PlayerEvent| Message::Backend(BackendEvent::Player(e));
    send(
        &mut app,
        Message::PlayCollection(Collection::Mix("flow".into()), false),
    )
    .await;
    // What the mock started with, before Flow, is done with.
    send(&mut app, event(PlayerEvent::TrackChanged(None))).await;
    for (track, heard_ms) in album.iter().take(3).zip([40_000u64, 10_000, 31_000]) {
        let duration_ms = u64::from(track.duration_secs) * 1000;
        send(
            &mut app,
            event(PlayerEvent::TrackChanged(Some(Box::new(track.clone())))),
        )
        .await;
        send(&mut app, event(PlayerEvent::Playing(true))).await;
        let mut at = 0;
        while at <= heard_ms {
            send(
                &mut app,
                event(PlayerEvent::Position {
                    position_ms: at,
                    duration_ms,
                }),
            )
            .await;
            at += 250;
        }
    }
    send(&mut app, event(PlayerEvent::TrackChanged(None))).await;
    let report = stats_report(&app, Period::Week).await;
    assert_eq!((report.plays, report.skips), (2, 1));
    assert_eq!(report.seconds, 40 + 31);
    let csv = app.stats.recorder.clone().csv().await.unwrap();
    assert!(csv.lines().skip(1).all(|l| l.contains(",flow,")), "{csv}");

    // Turned off, nothing more is recorded.
    send(&mut app, Message::Settings(SettingsMsg::RecordStats(false))).await;
    send(
        &mut app,
        event(PlayerEvent::TrackChanged(Some(Box::new(album[0].clone())))),
    )
    .await;
    for at in (0..=60_000).step_by(250) {
        send(
            &mut app,
            event(PlayerEvent::Position {
                position_ms: at,
                duration_ms: 200_000,
            }),
        )
        .await;
    }
    send(&mut app, event(PlayerEvent::TrackChanged(None))).await;
    assert_eq!(stats_report(&app, Period::Week).await.plays, 2);

    // The page shows them; its top tracks play.
    send(&mut app, Message::Navigate(Route::Stats)).await;
    let shown = app.stats.report.get().unwrap();
    assert_eq!(shown.plays, 2);
    send(&mut app, Message::PlayFrom(TrackSource::Stats, 0)).await;
    sync(&mut app).await;
    assert_eq!(app.playback.queue.len(), 2);

    send(&mut app, Message::Stats(StatsMsg::AskClear)).await;
    assert!(matches!(app.dialog, Some(Dialog::ClearStats)));
    send(&mut app, Message::CloseDialog).await;
    assert_eq!(
        stats_report(&app, Period::All).await.plays,
        2,
        "not without asking"
    );
    send(&mut app, Message::Stats(StatsMsg::AskClear)).await;
    send(&mut app, Message::Stats(StatsMsg::Clear)).await;
    assert!(app.dialog.is_none());
    let cleared = stats_report(&app, Period::All).await;
    assert_eq!((cleared.plays, cleared.skips, cleared.ever), (0, 0, false));
    assert_eq!(app.stats.report.get().unwrap().plays, 0);
    assert!(app.toasts.iter().any(|t| t.kind == ToastKind::Success));
}

#[tokio::test]
async fn the_stats_page_and_its_settings_render() {
    use crate::stats::calendar::DAY;
    use crate::stats::listening::Note;
    use crate::stats::store::Play;
    use crate::stats::{unix_now, Period, StatsMsg};
    let mut screens = Screens::new().await;
    for (look, theme, language) in [LOOKS[0], LOOKS[1]] {
        let mut settings = Settings::default();
        settings.appearance.theme = theme;
        settings.language = language;
        let mut app = logged_in(settings).await;

        // Nothing yet: a friendly word.
        send(&mut app, Message::Navigate(Route::Stats)).await;
        assert!(!app.stats.report.get().unwrap().ever);
        screens.draw(&app, &format!("{look}-stats-empty"));

        // A few weeks of listening, more of the first tracks.
        let tracks = app.playback.queue.clone();
        let now = unix_now();
        for (i, track) in tracks.iter().enumerate().take(12) {
            for k in 0..(14 - i) as i64 {
                let ts =
                    now - ((k * 3 + i as i64) % 26) * DAY - (k * 7_919 + i as i64 * 3_571) % 40_000;
                let play = Play {
                    seconds: track
                        .duration_secs
                        .min(240)
                        .saturating_sub((k as u32 % 4) * 20),
                    ..Play::of(track, ts, "album", false)
                };
                app.stats.recorder.note(Note::Play(play));
            }
        }
        for period in Period::ALL {
            send(&mut app, Message::Stats(StatsMsg::Period(period))).await;
            let report = app.stats.report.get().unwrap();
            assert_eq!(report.period, period);
            assert!(report.plays > 0);
            show(&mut app).await;
            screens.draw(&app, &format!("{look}-stats-{period:?}"));
        }
        let window = app.main_window.unwrap();
        let whole = Size::new(main_window_settings().size.width, 2_800.0);
        screens.draw_window(&app, &format!("{look}-stats-whole"), window, whole);

        // "Gérer dans Réglages › Confidentialité".
        send(&mut app, Message::Stats(StatsMsg::OpenSettings)).await;
        assert_eq!(app.history.current(), &Route::Settings);
        assert_eq!(app.settings_section, SettingsSection::Privacy);
        screens.draw(&app, &format!("{look}-settings-privacy"));
        send(&mut app, Message::Stats(StatsMsg::AskClear)).await;
        screens.draw(&app, &format!("{look}-dialog-clear-stats"));
    }
}

#[tokio::test]
async fn the_update_prompt_says_what_this_installation_can_do() {
    use dz_updater::Installation;
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    let shown = |app: &App, text: &str| simulate(app).find(text.to_owned()).is_ok();
    let (version, notes) = ("0.2.0".to_owned(), String::new());
    let available = UpdateStatus::Available { version, notes };
    let image = || "/home/me/DeezRust.AppImage".into();
    let page = "https://github.com/Dyskolos-Dev/DeezRust/releases/tag/v0.2.0";
    for (installation, says) in [
        (Installation::Setup, "installs it when you quit DeezRust."),
        (Installation::AppImage(image()), "replaces the AppImage"),
        (Installation::ReadOnlyAppImage(image()), "Not here:"),
        (Installation::Package, "Not for this package:"),
    ] {
        let by_itself = installation.updates_itself();
        app.installation = installation;
        send(
            &mut app,
            Message::Backend(BackendEvent::Update(available.clone())),
        )
        .await;
        // The banner, over any page.
        send(&mut app, Message::Navigate(Route::Home)).await;
        assert_eq!(shown(&app, "Download"), by_itself);
        assert_eq!(shown(&app, "Open the download page"), !by_itself);
        if !by_itself {
            let mut ui = simulate(&app);
            ui.click("Open the download page").unwrap();
            let sent: Vec<_> = ui.into_messages().collect();
            assert!(matches!(&sent[..], [Message::OpenUrl(url)] if url == page));
        }
        // The settings.
        send(&mut app, Message::Navigate(Route::Settings)).await;
        send(&mut app, Message::SettingsSection(SettingsSection::Updates)).await;
        let i18n = app.i18n;
        let key = match &app.installation {
            Installation::Setup => "settings.updates.auto_install_desc",
            Installation::AppImage(_) => "settings.updates.auto_install_appimage",
            Installation::ReadOnlyAppImage(_) => "settings.updates.read_only_appimage",
            Installation::Package => "settings.updates.by_hand",
        };
        assert!(i18n.t(key).contains(says));
        assert!(shown(&app, i18n.t(key)), "{key}");
    }
}
