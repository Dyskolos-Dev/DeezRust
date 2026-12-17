//! Track rows: number or cover, title and artists, album, ♥, duration and a ⋯ menu.
use crate::app::{Collection, Ctx, Element, Message, TrackSource};
use crate::backend::{is_episode, DownloadAction, DownloadKey, DownloadTarget, PlayerCommand};
use crate::route::Route;
use crate::ui::dialog::PlaylistMsg;
use crate::ui::style;
use crate::ui::theme::{layout, radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::{artist_links, heart, icon_button, link, with_tip};
use crate::ui::widgets::context_menu::{self, context_menu, dropdown};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::format_time;
use crate::ui::widgets::icons::{icon, solid, Icon, Solid};
use dz_core::Track;
use dz_deezer::MixKind;
use iced::widget::{button, column, container, hover, row, text};
use iced::{Alignment, Length};

pub struct RowOptions {
    /// 1-based number shown in the first column.
    pub number: usize,
    pub show_album: bool,
    pub show_cover: bool,
}

/// The "now playing" bars, gently animated.
pub fn playing_bars<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let glyph = if cx.playing && cx.animations && (cx.phase * 2.5) as u32 % 2 == 1 {
        Icon::AudioWaveform
    } else {
        Icon::AudioLines
    };
    icon(glyph, 16.0).color(cx.pal.accent).into()
}

/// Where the download of a track is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copy {
    None,
    Pending,
    Here,
}

fn copy_of(cx: &Ctx<'_>, track: &Track) -> Copy {
    if cx.downloads.tracks.contains(&track.id) {
        Copy::Here
    } else if cx.downloads.pending.contains(&track.id) {
        Copy::Pending
    } else {
        Copy::None
    }
}

/// Downloads a track, or shows that it is there or on its way.
fn download_button<'a>(cx: &Ctx<'a>, track: &Track) -> Element<'a> {
    let pal = cx.pal;
    let mark = |glyph, color, tip| {
        with_tip(
            cx,
            container(icon(glyph, 16.0).color(color)).center(32),
            tip,
        )
    };
    match copy_of(cx, track) {
        Copy::Here => mark(Icon::CircleArrowDown, pal.accent, cx.t("downloads.done")),
        Copy::Pending => mark(Icon::Clock3, pal.faint, cx.t("downloads.queued")),
        Copy::None => {
            let message = Message::Download(DownloadTarget::Track(track.clone()));
            let message = (track.readable && !is_episode(track)).then_some(message);
            icon_button(pal, Icon::Download, 16.0, false, message).into()
        }
    }
}

/// The menu of a track (right click or ⋯) shown in `source`.
pub fn track_menu<'a>(cx: &Ctx<'a>, track: &Track, source: &TrackSource) -> Element<'a> {
    let favourite = cx.favourites.contains(&track.id);
    let mut items = vec![
        context_menu::item(
            cx,
            Icon::ListStart,
            cx.t("menu.play_next"),
            Message::Player(PlayerCommand::PlayNext(vec![track.clone()])),
        ),
        context_menu::item(
            cx,
            Icon::ListEnd,
            cx.t("menu.add_to_queue"),
            Message::Player(PlayerCommand::Enqueue(vec![track.clone()])),
        ),
        context_menu::item(
            cx,
            Icon::Heart,
            cx.t(if favourite {
                "menu.remove_favourite"
            } else {
                "menu.add_favourite"
            }),
            Message::ToggleFavourite(track.clone()),
        ),
        context_menu::item(
            cx,
            Icon::ListPlus,
            cx.t("menu.add_to_playlist"),
            Message::Playlist(PlaylistMsg::Pick(vec![track.clone()])),
        ),
        context_menu::item(
            cx,
            Icon::Radio,
            cx.t("menu.track_mix"),
            Message::PlayCollection(Collection::Mix(MixKind::Track(track.id).id()), false),
        ),
        match copy_of(cx, track) {
            Copy::None => context_menu::item(
                cx,
                Icon::Download,
                cx.t("menu.download"),
                Message::Download(DownloadTarget::Track(track.clone())),
            ),
            Copy::Pending => context_menu::item(
                cx,
                Icon::X,
                cx.t("menu.cancel_download"),
                Message::ChangeDownload(DownloadKey::Track(track.id), DownloadAction::Cancel),
            ),
            Copy::Here => context_menu::item(
                cx,
                Icon::Trash2,
                cx.t("menu.remove_download"),
                Message::ChangeDownload(DownloadKey::Track(track.id), DownloadAction::Remove),
            ),
        },
        context_menu::item(
            cx,
            Icon::Disc3,
            cx.t("menu.go_album"),
            Message::Navigate(Route::Album(track.album.id)),
        ),
    ];
    if let TrackSource::Playlist(id) = source {
        if cx.own_playlists.contains(id) {
            items.push(context_menu::item(
                cx,
                Icon::ListMinus,
                cx.t("menu.remove_from_playlist"),
                Message::Playlist(PlaylistMsg::Remove(*id, Box::new(track.clone()))),
            ));
        }
    }
    if let Some(artist) = track.artists.first() {
        items.push(context_menu::item(
            cx,
            Icon::UserRound,
            cx.t("menu.go_artist"),
            Message::Navigate(Route::Artist(artist.id)),
        ));
    }
    items.push(context_menu::item(
        cx,
        Icon::Link,
        cx.t("menu.copy_link"),
        Message::CopyLink(format!("https://www.deezer.com/track/{}", track.id)),
    ));
    context_menu::panel(cx, None, items, 270.0)
}

pub fn track_row<'a>(
    cx: &Ctx<'a>,
    track: &'a Track,
    source: TrackSource,
    index: usize,
    options: RowOptions,
) -> Element<'a> {
    let pal = cx.pal;
    let c = *cx;
    let is_current = cx.current == Some(track.id);
    let play = Message::PlayFrom(source.clone(), index);
    let menu_source = source.clone();
    let compact = cx.compact;
    // Without network, only what was downloaded plays.
    let available = cx.online || copy_of(cx, track) == Copy::Here;

    let number: Element<'a> = if is_current {
        playing_bars(cx)
    } else {
        hover(
            container(
                text(options.number.to_string())
                    .size(size::BODY)
                    .color(pal.muted),
            )
            .center_x(28),
            container(solid(Solid::Play, 14.0, pal.text)).center_x(28),
        )
    };
    let number = container(number).width(28).align_x(Alignment::Center);

    let mut title_line = row![text(track.title.as_str())
        .size(size::BODY)
        .font(SEMIBOLD)
        .color(match (is_current, available) {
            (true, _) => pal.accent_text,
            (false, true) => pal.text,
            (false, false) => pal.faint,
        })
        .wrapping(text::Wrapping::None)]
    .spacing(space::S)
    .align_y(Alignment::Center);
    if let Some(version) = &track.version {
        title_line = title_line.push(
            text(version.as_str())
                .size(size::BODY)
                .color(pal.muted)
                .wrapping(text::Wrapping::None),
        );
    }
    if track.explicit {
        title_line = title_line.push(
            container(text("E").size(size::TINY - 1.0).font(SEMIBOLD))
                .padding([0.0, 4.0])
                .style(style::badge(pal)),
        );
    }
    let titles: Element<'a> = if compact {
        row![
            container(title_line)
                .width(Length::FillPortion(3))
                .clip(true),
            container(artist_links(
                cx,
                &track.artists,
                size::SMALL + 0.5,
                pal.muted
            ))
            .width(Length::FillPortion(2))
            .clip(true),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center)
        .into()
    } else {
        column![
            container(title_line).clip(true),
            artist_links(cx, &track.artists, size::SMALL + 0.5, pal.muted),
        ]
        .spacing(space::XXS)
        .into()
    };

    let mut content = row![number].spacing(space::M).align_y(Alignment::Center);
    if options.show_cover && !compact {
        content = content.push(art(cx, &track.album.cover, 40.0, radius::S - 2.0));
    }
    content = content.push(container(titles).width(Length::FillPortion(5)).clip(true));
    if options.show_album {
        content = content.push(
            container(link(
                pal,
                track.album.title.as_str(),
                size::SMALL + 0.5,
                pal.muted,
                Message::Navigate(Route::Album(track.album.id)),
            ))
            .width(Length::FillPortion(3))
            .clip(true),
        );
    }
    let favourite = cx.favourites.contains(&track.id);
    content = content
        .push(download_button(cx, track))
        .push(heart(pal, track, favourite))
        .push(
            container(
                text(format_time(u64::from(track.duration_secs) * 1000))
                    .size(size::SMALL + 0.5)
                    .color(pal.muted),
            )
            .width(48)
            .align_x(Alignment::End),
        )
        .push(dropdown(
            container(icon(Icon::Ellipsis, 18.0).color(pal.muted)).center(32),
            move || track_menu(&c, track, &menu_source),
        ));

    let height = if compact {
        layout::ROW_COMPACT
    } else {
        layout::ROW
    };
    let row_button = button(content.height(Length::Fill))
        .width(Length::Fill)
        .height(height)
        .padding([0.0, space::M])
        .style(style::row(pal, is_current))
        .on_press(play);
    context_menu(row_button, move || track_menu(&c, track, &source)).into()
}

/// Column titles above a track list.
pub fn list_header<'a>(cx: &Ctx<'a>, show_album: bool, show_cover: bool) -> Element<'a> {
    let pal = cx.pal;
    let label = |key: &'static str| text(cx.t(key)).size(size::SMALL).color(pal.faint);
    let mut r = row![container(text("#").size(size::SMALL).color(pal.faint)).center_x(28)]
        .spacing(space::M)
        .align_y(Alignment::Center);
    if show_cover && !cx.compact {
        r = r.push(iced::widget::space().width(40));
    }
    r = r.push(container(label("list.title")).width(Length::FillPortion(5)));
    if show_album {
        r = r.push(container(label("list.album")).width(Length::FillPortion(3)));
    }
    r = r
        .push(iced::widget::space().width(32))
        .push(iced::widget::space().width(32))
        .push(
            container(icon(Icon::Clock3, 14.0).color(pal.faint))
                .width(48)
                .align_x(Alignment::End),
        )
        .push(iced::widget::space().width(32));
    column![
        container(r).padding([space::S, space::M]),
        iced::widget::rule::horizontal(1).style(style::divider(pal)),
    ]
    .spacing(space::XS)
    .into()
}

/// Rows built at once beyond what may be in view, and the step by which they change.
const STEP: usize = 10;
/// The most that comes above a list on its page, and the tallest window.
const ABOVE: f32 = 900.0;
const WINDOW: f32 = 2_400.0;

/// Which of `count` rows, `pitch` pixels apart, may be in view at this scroll offset. The exact
/// place of the list on the page is not known: this is generous on both sides.
fn rows_in_reach(count: usize, pitch: f32, scroll: f32) -> std::ops::Range<usize> {
    let fit = ((ABOVE + WINDOW) / pitch) as usize + 2 * STEP;
    let first = ((scroll - ABOVE).max(0.0) / pitch) as usize / STEP * STEP;
    // Scrolled past the end (a shorter list took the place of a long one).
    let first = first.min(count.saturating_sub(fit));
    first..count.min(first + fit)
}

/// A full track list with its header. Only the rows near the view are built, so that lists of
/// thousands stay smooth.
pub fn track_list<'a>(
    cx: &Ctx<'a>,
    tracks: &'a [Track],
    source: TrackSource,
    show_album: bool,
    show_cover: bool,
) -> Element<'a> {
    rows_of(
        cx,
        tracks,
        (tracks.len(), |n| n),
        source,
        show_album,
        show_cover,
    )
}

/// A track list shown in another order, or filtered: `order` holds the indices in `tracks` of
/// the rows. A row plays the list as shown, from that row.
pub fn shown_track_list<'a>(
    cx: &Ctx<'a>,
    tracks: &'a [Track],
    order: &[usize],
    source: TrackSource,
    show_album: bool,
    show_cover: bool,
) -> Element<'a> {
    let row = |n: usize| order[n];
    rows_of(
        cx,
        tracks,
        (order.len(), row),
        source,
        show_album,
        show_cover,
    )
}

/// The header and the rows of a list of `count` rows, the `n`th showing `tracks[track(n)]`.
fn rows_of<'a>(
    cx: &Ctx<'a>,
    tracks: &'a [Track],
    (count, track): (usize, impl Fn(usize) -> usize),
    source: TrackSource,
    show_album: bool,
    show_cover: bool,
) -> Element<'a> {
    let height = if cx.compact {
        layout::ROW_COMPACT
    } else {
        layout::ROW
    };
    let pitch = height + space::XXS;
    let reach = rows_in_reach(count, pitch, cx.scroll);
    let blank = |rows: usize| {
        (rows > 0).then(|| iced::widget::space().height(rows as f32 * pitch - space::XXS))
    };
    let (before, after) = (blank(reach.start), blank(count - reach.end));
    let rows = reach.map(|i| {
        track_row(
            cx,
            &tracks[track(i)],
            source.clone(),
            i,
            RowOptions {
                number: i + 1,
                show_album,
                show_cover,
            },
        )
    });
    column![
        list_header(cx, show_album, show_cover),
        column![before].extend(rows).push(after).spacing(space::XXS)
    ]
    .spacing(space::XS)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_in_view_is_built_and_few_others() {
        let pitch = layout::ROW + space::XXS;
        let count = 5_000;
        assert_eq!(rows_in_reach(20, pitch, 0.0), 0..20);
        for above in [0.0, 420.0, ABOVE] {
            for scroll in [0.0, 333.0, 10_000.0, 150_000.0, count as f32 * pitch] {
                let reach = rows_in_reach(count, pitch, scroll);
                assert!(reach.len() < 100, "{}", reach.len());
                let at = |y: f32| ((y - above).max(0.0) / pitch) as usize;
                assert!(reach.start <= at(scroll));
                assert!(reach.end >= at(scroll + 1_400.0).min(count));
            }
        }
        // A stale offset still shows the end of a shorter list.
        assert_eq!(rows_in_reach(150, pitch, 100_000.0).end, 150);
    }
}
