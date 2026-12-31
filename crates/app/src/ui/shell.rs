//! The main window: sidebar, main area with its top bar, side panel, player bar and toasts.
use crate::app::{
    App, Ctx, Element, Message, Panel, RemoteMsg, Session, MAIN_SCROLL, SEARCH_INPUT,
};
use crate::backend::UpdateStatus;
use crate::pages;
use crate::route::Route;
use crate::ui::brand;
use crate::ui::command_palette;
use crate::ui::dialog::{self, PlaylistMsg};
use crate::ui::style;
use crate::ui::theme::{alpha, layout, radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::{icon_button, icon_button_tip, link, secondary, with_tip};
use crate::ui::widgets::context_menu::{self, dropdown};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::ellipsize;
use crate::ui::widgets::icons::{icon, Icon};
use crate::ui::widgets::toast::toasts;
use crate::ui::{now_playing, player_bar, widgets};
use iced::widget::{
    button, column, container, opaque, row, rule, scrollable, space as gap, stack, text,
    text_input, tooltip, Column,
};
use iced::{Alignment, Length, Padding};

pub fn view(app: &App) -> Element<'_> {
    let cx = app.ctx();
    let body: Element<'_> = match &app.session {
        Session::Restoring => splash(&cx, None),
        Session::Unreachable(reason) => splash(&cx, Some((reason, app.restoring))),
        Session::LoggedOut(form) => pages::login::view(&cx, form),
        Session::LoggedIn(_) => logged_in(app, &cx),
    };
    let screen = container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::bg(cx.pal));
    let dialog = app.dialog.as_ref().map(|d| dialog::view(app, &cx, d));
    stack![screen]
        .push(dialog)
        .push(command_palette::view(app, &cx))
        .push(toasts(&cx, &app.toasts))
        .into()
}

/// The start screen; `problem` is why the saved session cannot be used yet, and whether it is
/// being tried again.
fn splash<'a>(cx: &Ctx<'a>, problem: Option<(&'a String, bool)>) -> Element<'a> {
    let mut content = column![brand::logo(72.0), brand::wordmark(cx.pal, size::H1)]
        .spacing(space::M)
        .align_x(Alignment::Center);
    if let Some((reason, trying)) = problem {
        content = content
            .push(text(reason.as_str()).size(size::BODY).color(cx.pal.muted))
            .push(secondary(
                cx.pal,
                Some(Icon::RefreshCw),
                cx.t("action.retry"),
                (!trying).then_some(Message::RetrySession),
            ));
    }
    container(content).center(Length::Fill).into()
}

/// Shown for as long as Deezer cannot be reached.
fn offline_banner<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    container(
        row![
            icon(Icon::WifiOff, 16.0).color(pal.danger),
            text(cx.t(if cx.downloads.tracks.is_empty() {
                "offline.banner"
            } else {
                "offline.banner_downloads"
            }))
            .size(size::SMALL + 0.5),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center),
    )
    .center_x(Length::Fill)
    .padding([space::XS + 2.0, space::L])
    .style(style::filled(alpha(pal.danger, 0.16), 0.0))
    .into()
}

/// A new version of DeezRust, until it is installed, skipped or put off.
fn update_banner<'a>(app: &'a App, cx: &Ctx<'a>) -> Option<Element<'a>> {
    let pal = cx.pal;
    let (label, notes) = match &app.update_status {
        UpdateStatus::Available { version, notes } | UpdateStatus::Ready { version, notes } => {
            if app.update_dismissed.as_ref() == Some(version) {
                return None;
            }
            let key = match app.update_status {
                UpdateStatus::Ready { .. } => "updates.banner_ready",
                _ => "updates.banner_available",
            };
            (cx.i18n.tf(key, &[("version", version)]), notes.as_str())
        }
        UpdateStatus::Downloading { version, progress } if app.update_wanted => {
            let percent = format!("{:.0}", progress * 100.0);
            let values = [("version", version.as_str()), ("percent", &percent)];
            (cx.i18n.tf("updates.downloading", &values), "")
        }
        _ => return None,
    };
    let action = |key: &'static str, message| {
        link(pal, cx.t(key), size::SMALL + 0.5, pal.accent_text, message)
    };
    let mut bar = row![
        icon(Icon::Sparkles, 16.0).color(pal.accent),
        text(label).size(size::SMALL + 0.5).font(SEMIBOLD),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);
    if !notes.trim().is_empty() {
        bar = bar.push(action("updates.notes", Message::ShowUpdateNotes));
    }
    match &app.update_status {
        UpdateStatus::Available { .. } if !app.installation.updates_itself() => {
            bar = bar
                .push(action("updates.open_page", app.open_release()))
                .push(action("updates.skip", Message::SkipUpdate));
        }
        UpdateStatus::Available { .. } => {
            bar = bar
                .push(action("updates.download", Message::DownloadUpdate))
                .push(action("updates.skip", Message::SkipUpdate));
        }
        UpdateStatus::Ready { .. } => {
            bar = bar
                .push(action("updates.install", Message::InstallUpdate))
                .push(action("updates.skip", Message::SkipUpdate));
        }
        _ => {}
    }
    if app.update_offer().is_some() {
        let later = Some(Message::DismissUpdate);
        let close = icon_button(pal, Icon::X, 12.0, false, later);
        bar = bar.push(with_tip(cx, close, cx.t("updates.later")));
    }
    let banner = container(bar)
        .center_x(Length::Fill)
        .padding([space::XS, space::L])
        .style(style::filled(alpha(pal.accent, 0.14), 0.0));
    Some(banner.into())
}

fn logged_in<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let Some(fs) = &app.full_screen else {
        return window_content(app, cx);
    };
    let player = now_playing::view(app, cx, fs);
    if fs.covers(cx.animations) {
        return player;
    }
    // Opening or closing: the window shows through it.
    stack![window_content(app, cx), opaque(player)].into()
}

/// Sidebar, main area, side panel and player bar.
fn window_content<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let main = main_area(app, cx);
    let mut middle = row![sidebar(app, cx), main].spacing(space::S);
    if let Some(panel) = app.panel {
        let content = match panel {
            Panel::Queue => pages::queue::view(app, cx),
            Panel::Lyrics => pages::lyrics::view(app, cx),
        };
        middle = middle.push(
            container(content)
                .width(layout::SIDE_PANEL)
                .height(Length::Fill)
                .style(style::panel(cx.pal))
                .clip(true),
        );
    }
    let banner = (!app.online).then(|| offline_banner(cx));
    column![
        banner,
        update_banner(app, cx),
        container(middle.height(Length::Fill)).padding(Padding {
            top: space::S,
            right: space::S,
            bottom: 0.0,
            left: space::S,
        }),
        player_bar::view(app, cx),
    ]
    .into()
}

fn main_area<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let page = pages::view(app, cx);
    let scroll = scrollable(
        container(page)
            .width(Length::Fill)
            .padding(Padding::default().bottom(space::XXXL)),
    )
    .id(MAIN_SCROLL)
    .direction(style::slim())
    .on_scroll(|viewport| Message::Scrolled(viewport.absolute_offset().y))
    .height(Length::Fill)
    .style(style::scroll(cx.pal));
    container(stack![scroll, top_bar(app, cx)])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::panel(cx.pal))
        .clip(true)
        .into()
}

fn round_nav<'a>(
    cx: &Ctx<'a>,
    glyph: Icon,
    tip: &'a str,
    enabled: bool,
    message: Message,
) -> Element<'a> {
    let pal = cx.pal;
    let b = button(container(icon(glyph, 18.0)).center(32))
        .padding(0)
        .style(move |theme, status| {
            let mut s = style::icon(pal, false)(theme, status);
            s.background = Some(iced::Background::Color(alpha(pal.bg, 0.72)));
            if enabled {
                s.text_color = pal.text;
            }
            s
        })
        .on_press_maybe(enabled.then_some(message));
    with_tip(cx, b, tip)
}

/// Pairs a phone; in the accent's colour while one is connected. During a party, leads to it.
fn phone_button<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let party = app.remote.hosting.party.is_some();
    let on = party || app.remote.connected();
    let (glyph, tip) = if party {
        (Icon::PartyPopper, "party.title")
    } else {
        (Icon::Smartphone, "remote.title")
    };
    let b = button(container(icon(glyph, 18.0)).center(36))
        .padding(0)
        .style(move |theme, status| button::Style {
            background: Some(iced::Background::Color(alpha(pal.bg, 0.72))),
            ..style::icon(pal, on)(theme, status)
        })
        .on_press(Message::Remote(RemoteMsg::Open));
    let tip = container(text(cx.t(tip)).size(size::SMALL)).padding([space::XS, space::S]);
    tooltip(b, tip, tooltip::Position::Bottom)
        .gap(6)
        .style(style::elevated(pal))
        .into()
}

fn top_bar<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let search = text_input(cx.t("search.placeholder"), &app.search.query)
        .id(SEARCH_INPUT)
        .on_input(Message::SearchInput)
        .icon(text_input::Icon {
            font: widgets::icons::LUCIDE,
            code_point: char::from(Icon::Search),
            size: Some(16.into()),
            spacing: 10.0,
            side: text_input::Side::Left,
        })
        .padding([space::S + 1.0, space::L])
        .size(size::BODY)
        .width(360)
        .style(style::input(pal));

    let user_name = match &app.session {
        Session::LoggedIn(user) => user.name.clone(),
        _ => String::new(),
    };
    let user_picture = match &app.session {
        Session::LoggedIn(user) => Some(user.picture.clone()),
        _ => None,
    };
    let c = *cx;
    let avatar: Element<'a> = match &user_picture {
        Some(p) => art(cx, p, 32.0, 16.0),
        None => icon(Icon::CircleUserRound, 28.0).into(),
    };
    let account = dropdown(
        container(avatar)
            .padding(2)
            .style(style::filled(alpha(pal.bg, 0.72), radius::PILL)),
        move || {
            context_menu::panel(
                &c,
                Some(user_name.clone()),
                vec![
                    context_menu::item(
                        &c,
                        Icon::Settings,
                        c.t("nav.settings"),
                        Message::Navigate(Route::Settings),
                    ),
                    context_menu::item(
                        &c,
                        Icon::Download,
                        c.t("nav.downloads"),
                        Message::Navigate(Route::Downloads),
                    ),
                    context_menu::separator(&c),
                    context_menu::danger_item(
                        &c,
                        Icon::LogOut,
                        c.t("account.logout"),
                        Message::Login(crate::app::LoginMsg::Logout),
                    ),
                ],
                220.0,
            )
        },
    );

    let bar = row![
        round_nav(
            cx,
            Icon::ChevronLeft,
            cx.t("nav.back"),
            app.history.can_go_back(),
            Message::Back
        ),
        round_nav(
            cx,
            Icon::ChevronRight,
            cx.t("nav.forward"),
            app.history.can_go_forward(),
            Message::Forward
        ),
        gap().width(space::S),
        search,
        gap().width(Length::Fill),
        phone_button(app, cx),
        account,
    ]
    .spacing(space::S)
    .align_y(Alignment::Center)
    .padding([space::M, space::L]);
    if app.scroll <= 12.0 {
        return bar.into();
    }
    // Content is passing underneath: hide it, and keep clicks from reaching it.
    opaque(
        container(column![bar, rule::horizontal(1).style(style::divider(pal))])
            .width(Length::Fill)
            .style(move |theme| container::Style {
                border: iced::border::rounded(iced::border::top(radius::L)),
                ..style::filled(pal.surface, 0.0)(theme)
            }),
    )
}

fn nav_entry<'a>(
    cx: &Ctx<'a>,
    glyph: Icon,
    label: &'a str,
    route: Route,
    current: &Route,
) -> Element<'a> {
    let active = *current == route;
    button(
        row![
            icon(glyph, 18.0).color(if active { cx.pal.accent } else { cx.pal.muted }),
            text(label).size(size::BODY).font(SEMIBOLD),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::S + 1.0, space::M])
    .style(style::nav(cx.pal, active))
    .on_press(Message::Navigate(route))
    .into()
}

fn heading<'a>(cx: &Ctx<'a>, label: &'a str) -> Element<'a> {
    container(
        text(label)
            .size(size::TINY + 0.5)
            .font(SEMIBOLD)
            .color(cx.pal.faint),
    )
    .padding(Padding {
        top: space::L,
        right: space::M,
        bottom: space::XS,
        left: space::M,
    })
    .into()
}

fn sidebar<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let current = app.history.current();
    let pal = cx.pal;
    // The sidebar has one width for now; `narrow` is for a collapsed one.
    let logo = brand::lockup(pal, false);

    let main_nav = column![
        nav_entry(cx, Icon::House, cx.t("nav.home"), Route::Home, current),
        nav_entry(
            cx,
            Icon::Compass,
            cx.t("nav.explore"),
            Route::Explore,
            current
        ),
        nav_entry(cx, Icon::Search, cx.t("nav.search"), Route::Search, current),
        heading(cx, cx.t("nav.library")),
        nav_entry(
            cx,
            Icon::Heart,
            cx.t("nav.favourites"),
            Route::Favourites,
            current
        ),
        nav_entry(
            cx,
            Icon::ListMusic,
            cx.t("nav.playlists"),
            Route::Playlists,
            current
        ),
        nav_entry(cx, Icon::Disc3, cx.t("nav.albums"), Route::Albums, current),
        nav_entry(
            cx,
            Icon::Users,
            cx.t("nav.artists"),
            Route::Artists,
            current
        ),
        nav_entry(
            cx,
            Icon::Podcast,
            cx.t("nav.podcasts"),
            Route::Podcasts,
            current
        ),
        nav_entry(
            cx,
            Icon::History,
            cx.t("nav.history"),
            Route::History,
            current
        ),
        nav_entry(
            cx,
            Icon::ChartColumn,
            cx.t("nav.stats"),
            Route::Stats,
            current
        ),
        nav_entry(
            cx,
            Icon::HardDriveDownload,
            cx.t("nav.downloaded"),
            Route::Downloaded,
            current
        ),
        row![
            container(heading(cx, cx.t("nav.your_playlists"))).width(Length::Fill),
            with_tip(
                cx,
                icon_button(
                    pal,
                    Icon::Plus,
                    14.0,
                    false,
                    Some(Message::Playlist(PlaylistMsg::New(Vec::new()))),
                ),
                cx.t("playlist.new"),
            ),
        ]
        .align_y(Alignment::End),
    ]
    .spacing(space::XXS);

    // Without an account yet, those that can be listened to.
    let downloaded = || {
        let library = app.library.offline.get().filter(|_| app.account_pending);
        library.map(|l| &l.playlists)
    };
    let playlists: Element<'a> = match app.library.playlists.get().or_else(downloaded) {
        Some(list) => Column::with_children(list.iter().map(|p| {
            let active = *current == Route::Playlist(p.id);
            button(
                row![
                    art(cx, &p.picture, 32.0, radius::S - 2.0),
                    text(ellipsize(&p.title, 24))
                        .size(size::SMALL + 0.5)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(space::M)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([space::XS, space::M])
            .style(style::nav(pal, active))
            .on_press(Message::Navigate(Route::Playlist(p.id)))
            .into()
        }))
        .spacing(space::XXS)
        .into(),
        None => widgets::skeleton::rows(cx, 4),
    };

    let active_downloads = app.downloads.active();
    let downloads_label: Element<'a> = if active_downloads > 0 {
        row![
            text(cx.t("nav.downloads")).size(size::BODY).font(SEMIBOLD),
            gap().width(Length::Fill),
            container(
                text(active_downloads.to_string())
                    .size(size::TINY)
                    .font(SEMIBOLD)
                    .color(pal.on_accent)
            )
            .padding([1.0, 7.0])
            .style(style::filled(pal.accent, radius::PILL)),
        ]
        .align_y(Alignment::Center)
        .into()
    } else {
        text(cx.t("nav.downloads"))
            .size(size::BODY)
            .font(SEMIBOLD)
            .into()
    };
    let downloads_active = *current == Route::Downloads;
    let downloads = button(
        row![
            icon(Icon::Download, 18.0).color(if downloads_active {
                pal.accent
            } else {
                pal.muted
            }),
            downloads_label,
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::S + 1.0, space::M])
    .style(style::nav(pal, downloads_active))
    .on_press(Message::Navigate(Route::Downloads));

    let bottom = column![
        downloads,
        nav_entry(
            cx,
            Icon::Settings,
            cx.t("nav.settings"),
            Route::Settings,
            current
        ),
    ]
    .spacing(space::XXS);

    container(
        column![
            container(logo).padding([space::S, space::M]),
            scrollable(column![main_nav, playlists].spacing(space::XXS))
                .direction(style::slim())
                .height(Length::Fill)
                .style(style::scroll_quiet(pal)),
            bottom,
        ]
        .spacing(space::M),
    )
    .width(layout::SIDEBAR)
    .height(Length::Fill)
    .padding([space::S, space::XS])
    .into()
}

/// Quick picker for the output device (player bar).
pub fn device_picker<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let c = *cx;
    let selected = app.settings.audio.output_device.clone();
    let devices = app.devices.get().cloned().unwrap_or_default();
    let trigger = with_tip(
        cx,
        container(icon(Icon::MonitorSpeaker, 18.0).color(cx.pal.muted)).center(32),
        cx.t("player.device"),
    );
    dropdown(trigger, move || {
        let mut items = vec![context_menu::choice(
            &c,
            c.t("settings.audio.default_device"),
            selected.is_none(),
            Message::Settings(crate::pages::settings::SettingsMsg::OutputDevice(None)),
        )];
        items.extend(devices.iter().map(|d| {
            context_menu::choice(
                &c,
                d.clone(),
                selected.as_deref() == Some(d.as_str()),
                Message::Settings(crate::pages::settings::SettingsMsg::OutputDevice(Some(
                    d.clone(),
                ))),
            )
        }));
        context_menu::panel(&c, Some(c.t("player.device").to_owned()), items, 320.0)
    })
    .into()
}

/// Small helper reused by the player bar and the mini-player.
pub fn toggle_icon<'a>(
    cx: &Ctx<'a>,
    glyph: Icon,
    on: bool,
    tip: &'a str,
    message: Message,
) -> Element<'a> {
    icon_button_tip(cx, glyph, 18.0, on, tip, Some(message))
}
