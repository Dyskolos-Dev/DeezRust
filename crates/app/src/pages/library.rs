//! Library pages: favourite tracks, playlists, albums, artists, podcasts, downloaded.
use crate::app::{App, Ctx, Element, Loadable, Message, TrackSource};
use crate::pages::{inset, notice, padded, page_title};
use crate::ui::theme::{size, space};
use crate::ui::widgets::buttons::fab;
use crate::ui::widgets::carousel::{cards_in_reach, grid, section};
use crate::ui::widgets::cover::item_card;
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::skeleton;
use crate::ui::widgets::track_row::track_list;
use dz_core::{Item, Track};
use iced::widget::{column, row, text};
use iced::Alignment;

fn title_row<'a>(
    cx: &Ctx<'a>,
    title: &'a str,
    subtitle: Option<String>,
    play: Option<Message>,
) -> Element<'a> {
    let mut r = row![column![page_title(title)]
        .push(subtitle.map(|s| text(s).size(size::BODY).color(cx.pal.muted)))
        .spacing(space::XS)]
    .spacing(space::XL)
    .align_y(Alignment::Center);
    if let Some(play) = play {
        r = r.push(fab(cx.pal, false, 52.0, play));
    }
    r.into()
}

fn tracks_page<'a>(
    cx: &Ctx<'a>,
    title: &'a str,
    data: &'a Loadable<Vec<Track>>,
    source: TrackSource,
    empty: (Icon, &'a str, &'a str),
) -> Element<'a> {
    let body: Element<'a> = match data {
        Loadable::Loading => skeleton::rows(cx, 10),
        Loadable::Failed(e) => notice(cx, Icon::CircleAlert, cx.t("error.title"), e.clone()),
        Loadable::Loaded(tracks) if tracks.is_empty() => {
            notice(cx, empty.0, empty.1, empty.2.to_owned())
        }
        Loadable::Loaded(tracks) => track_list(cx, tracks, source.clone(), true, true),
    };
    let count = data
        .get()
        .map(|t| cx.i18n.count(t.len(), "count.tracks_one", "count.tracks"));
    let play = data
        .get()
        .filter(|t| !t.is_empty())
        .map(|_| Message::PlayFrom(source, 0));
    padded(column![title_row(cx, title, count, play), body].spacing(space::XL))
}

pub fn favourites<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    tracks_page(
        cx,
        cx.t("nav.favourites"),
        &app.library.favourites,
        TrackSource::Favourites,
        (
            Icon::Heart,
            cx.t("library.no_favourites_title"),
            cx.t("library.no_favourites"),
        ),
    )
}

pub fn history<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    tracks_page(
        cx,
        cx.t("nav.history"),
        &app.library.history,
        TrackSource::History,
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
            return padded(column![title_row(cx, title, None, None), body].spacing(space::XL));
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
            title_row(cx, title, Some(count), Some(play)),
            cards("nav.playlists", playlists.collect()),
            cards("nav.albums", albums.collect()),
            track_list(cx, &library.tracks, TrackSource::Offline, true, true),
        ]
        .spacing(space::XL),
    )
}

fn grid_page<'a, T>(
    cx: &Ctx<'a>,
    title: &'a str,
    data: &'a Loadable<Vec<T>>,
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
        Loadable::Loaded(list) => grid(
            list.iter()
                .take(cards_in_reach(cx))
                .map(|x| item_card(cx, &to_item(x)))
                .collect(),
        ),
    };
    let count = data.get().map(|l| l.len().to_string());
    padded(column![inset(title_row(cx, title, count, None)), body].spacing(space::XL))
}

pub fn playlists<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    grid_page(cx, cx.t("nav.playlists"), &app.library.playlists, |p| {
        Item::Playlist(p.clone())
    })
}

pub fn albums<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    grid_page(cx, cx.t("nav.albums"), &app.library.albums, |a| {
        Item::Album(a.clone())
    })
}

pub fn artists<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    grid_page(cx, cx.t("nav.artists"), &app.library.artists, |a| {
        Item::Artist(a.clone())
    })
}

pub fn podcasts<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    grid_page(cx, cx.t("nav.podcasts"), &app.library.podcasts, |p| {
        Item::Podcast(p.clone())
    })
}
