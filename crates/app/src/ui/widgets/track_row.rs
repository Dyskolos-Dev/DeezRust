//! Track rows: number or cover, title and artists, album, ♥, duration and a ⋯ menu.
use crate::app::{Ctx, Element, Message, TrackSource};
use crate::backend::{DownloadTarget, PlayerCommand};
use crate::route::Route;
use crate::ui::style;
use crate::ui::theme::{layout, radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::{artist_links, heart, link};
use crate::ui::widgets::context_menu::{self, context_menu, dropdown};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::format_time;
use crate::ui::widgets::icons::{icon, solid, Icon, Solid};
use dz_core::Track;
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

/// The menu of a track (right click or ⋯).
pub fn track_menu<'a>(cx: &Ctx<'a>, track: &Track) -> Element<'a> {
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
            Icon::Download,
            cx.t("menu.download"),
            Message::Download(DownloadTarget::Track(track.clone())),
        ),
        context_menu::item(
            cx,
            Icon::Disc3,
            cx.t("menu.go_album"),
            Message::Navigate(Route::Album(track.album.id)),
        ),
    ];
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
    context_menu::panel(cx, None, items, 236.0)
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
    let play = Message::PlayFrom(source, index);
    let compact = cx.compact;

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
        .color(if is_current { pal.accent } else { pal.text })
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
            move || track_menu(&c, track),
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
    context_menu(row_button, move || track_menu(&c, track)).into()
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

/// A full track list with its header.
pub fn track_list<'a>(
    cx: &Ctx<'a>,
    tracks: &'a [Track],
    source: TrackSource,
    show_album: bool,
    show_cover: bool,
) -> Element<'a> {
    let rows = tracks.iter().enumerate().map(|(i, t)| {
        track_row(
            cx,
            t,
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
        column(rows).spacing(space::XXS)
    ]
    .spacing(space::XS)
    .into()
}
