//! Library pages: favourite tracks, playlists, albums, artists, podcasts, downloaded.
use crate::app::{App, Ctx, Element, Loadable, Message, SortList, Sortable, TrackSource};
use crate::pages::{inset, notice, padded, page_title};
use crate::ui::theme::{size, space};
use crate::ui::widgets::buttons::fab;
use crate::ui::widgets::carousel::{cards_in_reach, grid, section};
use crate::ui::widgets::cover::item_card;
use crate::ui::widgets::header::{sort_menu, track_filter};
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::skeleton;
use crate::ui::widgets::track_row::{shown_track_list, track_list};
use dz_core::{Item, Track};
use iced::widget::{column, row, text};
use iced::{Alignment, Length};

/// The title of a page, its play button, and at the right end its `tools` (sort, filter).
fn title_row<'a>(
    cx: &Ctx<'a>,
    title: &'a str,
    subtitle: Option<String>,
    play: Option<Message>,
    tools: Vec<Element<'a>>,
) -> Element<'a> {
    let mut r = row![column![page_title(title)]
        .push(subtitle.map(|s| text(s).size(size::BODY).color(cx.pal.muted)))
        .spacing(space::XS)]
    .spacing(space::XL)
    .align_y(Alignment::Center);
    if let Some(play) = play {
        r = r.push(fab(cx.pal, false, 52.0, play));
    }
    if !tools.is_empty() {
        r = r
            .push(iced::widget::space().width(Length::Fill))
            .push(row(tools).spacing(space::M).align_y(Alignment::Center));
    }
    r.into()
}

/// A page of tracks; `sort`: they can be sorted and filtered, and how.
fn tracks_page<'a>(
    app: &'a App,
    cx: &Ctx<'a>,
    title: &'a str,
    (data, source, sort): (&'a Loadable<Vec<Track>>, TrackSource, Option<SortList>),
    empty: (Icon, &'a str, &'a str),
) -> Element<'a> {
    let shown = sort.and_then(|_| app.shown_tracks(&source));
    let body: Element<'a> = match (data, &shown) {
        (Loadable::Loading, _) => skeleton::rows(cx, 10),
        (Loadable::Failed(e), _) => notice(cx, Icon::CircleAlert, cx.t("error.title"), e.clone()),
        (Loadable::Loaded(tracks), _) if tracks.is_empty() => {
            notice(cx, empty.0, empty.1, empty.2.to_owned())
        }
        (Loadable::Loaded(_), Some(shown)) if shown.order.is_empty() => notice(
            cx,
            Icon::SearchX,
            cx.t("filter.no_match_title"),
            cx.t("filter.no_match").to_owned(),
        ),
        (Loadable::Loaded(_), Some(shown)) => {
            shown_track_list(cx, shown.tracks, &shown.order, source.clone(), true, true)
        }
        (Loadable::Loaded(tracks), None) => track_list(cx, tracks, source.clone(), true, true),
    };
    let count = data
        .get()
        .map(|t| cx.i18n.count(t.len(), "count.tracks_one", "count.tracks"));
    let play = shown
        .as_ref()
        .map_or(data.get().map(Vec::len), |s| Some(s.order.len()))
        .filter(|n| *n > 0)
        .map(|_| Message::PlayFrom(source.clone(), 0));
    let tools = match sort {
        Some(list) if data.get().is_some_and(|t| !t.is_empty()) => vec![
            track_filter(cx, source.clone(), app.track_filter(&source)),
            sort_menu(cx, list, app.sort_order(list)),
        ],
        _ => Vec::new(),
    };
    padded(column![title_row(cx, title, count, play, tools), body].spacing(space::XL))
}

pub fn favourites<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    tracks_page(
        app,
        cx,
        cx.t("nav.favourites"),
        (
            &app.library.favourites,
            TrackSource::Favourites,
            Some(SortList::Favourites),
        ),
        (
            Icon::Heart,
            cx.t("library.no_favourites_title"),
            cx.t("library.no_favourites"),
        ),
    )
}

pub fn history<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    tracks_page(
        app,
        cx,
        cx.t("nav.history"),
        (&app.library.history, TrackSource::History, None),
        (
            Icon::History,
            cx.t("library.no_history_title"),
            cx.t("library.no_history"),
        ),
    )
}

/// What plays without network: playlists and albums, then every track.
pub fn downloaded<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let title = cx.t("nav.downloaded");
    let library = match &app.library.offline {
        Loadable::Loaded(library) if !library.tracks.is_empty() => library,
        other => {
            let body = match other {
                Loadable::Loading => skeleton::rows(cx, 10),
                Loadable::Failed(e) => {
                    notice(cx, Icon::CircleAlert, cx.t("error.title"), e.clone())
                }
                Loadable::Loaded(_) => notice(
                    cx,
                    Icon::HardDriveDownload,
                    cx.t("library.no_offline_title"),
                    cx.t("library.no_offline").to_owned(),
                ),
            };
            let title = title_row(cx, title, None, None, Vec::new());
            return padded(column![title, body].spacing(space::XL));
        }
    };
    let cards = |title: &'static str, items: Vec<Item>| {
        (!items.is_empty()).then(|| {
            let cards = items.iter().map(|i| item_card(cx, i)).collect();
            section(cx, cx.t(title).to_owned(), None, cards, None)
        })
    };
    let count = library.tracks.len();
    let count = cx.i18n.count(count, "count.tracks_one", "count.tracks");
    let play = Message::PlayFrom(TrackSource::Offline, 0);
    let playlists = library.playlists.iter().cloned().map(Item::Playlist);
    let albums = library.albums.iter().cloned().map(Item::Album);
    padded(
        column![
            title_row(cx, title, Some(count), Some(play), Vec::new()),
            cards("nav.playlists", playlists.collect()),
            cards("nav.albums", albums.collect()),
            track_list(cx, &library.tracks, TrackSource::Offline, true, true),
        ]
        .spacing(space::XL),
    )
}

/// A grid of the library's playlists, albums, artists or podcasts, in the order `list` keeps.
fn grid_page<'a, T: Sortable>(
    app: &'a App,
    cx: &Ctx<'a>,
    title: &'a str,
    (data, list): (&'a Loadable<Vec<T>>, SortList),
    to_item: impl Fn(&T) -> Item,
) -> Element<'a> {
    let body: Element<'a> = match data {
        Loadable::Loading => column![skeleton::cards(cx, 5), skeleton::cards(cx, 5)].into(),
        Loadable::Failed(e) => notice(cx, Icon::CircleAlert, cx.t("error.title"), e.clone()),
        Loadable::Loaded(list) if list.is_empty() => notice(
            cx,
            Icon::Library,
            cx.t("library.empty_title"),
            cx.t("library.empty").to_owned(),
        ),
        Loadable::Loaded(items) => {
            let order = app.shown_items(list, items);
            grid(
                order
                    .iter()
                    .take(cards_in_reach(cx))
                    .map(|&i| item_card(cx, &to_item(&items[i])))
                    .collect(),
            )
        }
    };
    let count = data.get().map(|l| l.len().to_string());
    let tools = match data.get() {
        Some(items) if items.len() > 1 => vec![sort_menu(cx, list, app.sort_order(list))],
        _ => Vec::new(),
    };
    let title = inset(title_row(cx, title, count, None, tools));
    padded(column![title, body].spacing(space::XL))
}

pub fn playlists<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    grid_page(
        app,
        cx,
        cx.t("nav.playlists"),
        (&app.library.playlists, SortList::Playlists),
        |p| Item::Playlist(p.clone()),
    )
}

pub fn albums<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    grid_page(
        app,
        cx,
        cx.t("nav.albums"),
        (&app.library.albums, SortList::Albums),
        |a| Item::Album(a.clone()),
    )
}

pub fn artists<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    grid_page(
        app,
        cx,
        cx.t("nav.artists"),
        (&app.library.artists, SortList::Artists),
        |a| Item::Artist(a.clone()),
    )
}

pub fn podcasts<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    grid_page(
        app,
        cx,
        cx.t("nav.podcasts"),
        (&app.library.podcasts, SortList::Podcasts),
        |p| Item::Podcast(p.clone()),
    )
}
