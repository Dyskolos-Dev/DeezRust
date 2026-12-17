//! Playlist page.
use crate::app::{App, Collection, Ctx, Element, Message, SortList, TrackSource};
use crate::pages::album::{actions, total_duration, Actions};
use crate::pages::notice;
use crate::ui::dialog::PlaylistMsg;
use crate::ui::theme::{size, space, SEMIBOLD};
use crate::ui::widgets::header::{header, meta_line, sort_menu, track_filter, with_tools, Header};
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::track_row::{shown_track_list, track_list};
use dz_core::Playlist;
use iced::widget::{column, container, text};

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>, playlist: &'a Playlist) -> Element<'a> {
    let own = app.own_playlists.contains(&playlist.id);
    let more = if own {
        let title = || playlist.title.clone();
        vec![
            (
                Icon::Pencil,
                cx.t("playlist.rename"),
                Message::Playlist(PlaylistMsg::Rename(playlist.id, title())),
            ),
            (
                Icon::Trash2,
                cx.t("playlist.delete"),
                Message::Playlist(PlaylistMsg::AskDelete(playlist.id, title())),
            ),
        ]
    } else {
        Vec::new()
    };
    let creator: Option<Element<'a>> = playlist
        .creator
        .as_ref()
        .map(|c| text(c.name.as_str()).size(size::BODY).font(SEMIBOLD).into());
    let meta = column![]
        .push(
            playlist
                .description
                .as_ref()
                .map(|d| text(d.as_str()).size(size::BODY).color(cx.pal.muted)),
        )
        .push(meta_line(
            cx,
            creator,
            vec![
                cx.i18n
                    .count(playlist.tracks.len(), "count.tracks_one", "count.tracks"),
                total_duration(cx, playlist.tracks.iter().map(|t| t.duration_secs).sum()),
            ],
        ))
        .spacing(space::S);
    let source = TrackSource::Playlist(playlist.id);
    let shown = app.shown_tracks(&source);
    let list: Element<'a> = match &shown {
        _ if playlist.tracks.is_empty() => notice(
            cx,
            Icon::ListMusic,
            cx.t("playlist.empty_title"),
            cx.t("playlist.empty").to_owned(),
        ),
        Some(shown) if shown.order.is_empty() => notice(
            cx,
            Icon::SearchX,
            cx.t("filter.no_match_title"),
            cx.t("filter.no_match").to_owned(),
        ),
        Some(shown) => shown_track_list(cx, shown.tracks, &shown.order, source.clone(), true, true),
        None => track_list(cx, &playlist.tracks, source.clone(), true, true),
    };
    let tools = if playlist.tracks.is_empty() {
        Vec::new()
    } else {
        vec![
            track_filter(cx, source.clone(), app.track_filter(&source)),
            sort_menu(cx, SortList::Tracks, app.sort_order(SortList::Tracks)),
        ]
    };
    column![
        header(
            cx,
            Header {
                picture: &playlist.picture,
                round: false,
                kind: cx.t("kind.playlist").to_owned(),
                title: playlist.title.clone(),
                meta: meta.into(),
                actions: with_tools(
                    actions(
                        cx,
                        Actions {
                            collection: Collection::Playlist(playlist.id),
                            tracks: source,
                            saved: (!own && !playlist.is_loved_tracks)
                                .then(|| app.is_saved(&Collection::Playlist(playlist.id))),
                            link: format!("https://www.deezer.com/playlist/{}", playlist.id),
                            more,
                        },
                    ),
                    tools,
                ),
            },
        ),
        container(list).padding([0.0, space::XL]),
    ]
    .spacing(space::S)
    .into()
}
