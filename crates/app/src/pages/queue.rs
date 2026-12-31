//! Queue panel: the current track and what comes next, which can be put in another order. The
//! full-screen player lists what comes next with the same rows ([`upcoming`]).
use crate::app::{App, Ctx, Element, Message, Panel, TrackSource};
use crate::backend::PlayerCommand;
use crate::pages::notice;
use crate::ui::style;
use crate::ui::theme::{radius, size, space, BOLD, SEMIBOLD};
use crate::ui::widgets::buttons::{icon_button, icon_button_tip, link, with_tip};
use crate::ui::widgets::cover::{art, art_faded};
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::reorder::{hover_row, reorder, Content, Row};
use crate::ui::widgets::track_row::playing_bars;
use crate::ui::widgets::{ellipsize, format_time};
use dz_core::Track;
use iced::widget::{button, column, container, row, space as gap, text};
use iced::{Alignment, Length, Padding};

/// Tracks listed after the current one.
const SHOWN: usize = 100;
/// The right end of an upcoming row: its duration, or its two buttons under the mouse.
const BUTTONS: f32 = 60.0;

/// Title over artists, cut where the room ends.
fn names<'a>(cx: &Ctx<'a>, track: &Track, current: bool) -> Element<'a> {
    let pal = cx.pal;
    container(
        column![
            text(ellipsize(&track.title, 28))
                .size(size::BODY)
                .font(SEMIBOLD)
                .color(if current { pal.accent_text } else { pal.text })
                .wrapping(text::Wrapping::None),
            text(ellipsize(&track.artist_names(), 32))
                .size(size::SMALL)
                .color(pal.muted)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(space::XXS),
    )
    .width(Length::Fill)
    .clip(true)
    .into()
}

/// The track playing.
fn playing<'a>(cx: &Ctx<'a>, track: &'a Track, index: usize) -> Element<'a> {
    button(
        row![
            art(cx, &track.album.cover, 40.0, radius::S - 2.0),
            names(cx, track, true),
            playing_bars(cx),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::XS, space::S])
    .style(style::row(cx.pal, false))
    .on_press(Message::PlayFrom(TrackSource::Queue, index))
    .into()
}

/// How a list of upcoming tracks looks where it is.
pub struct Look {
    /// Over the full-screen player's backdrop, and how opaque its covers are there.
    pub glass: Option<f32>,
    pub shown: usize,
    pub padding: Padding,
}

/// One track that comes next: a click plays it; under the mouse, it can also be played next or
/// removed. `first`: it is next already.
fn upcoming_row<'a>(
    cx: &Ctx<'a>,
    track: &'a Track,
    index: usize,
    first: usize,
    look: &Look,
) -> Row<'a> {
    let pal = cx.pal;
    let cover = match look.glass {
        Some(opacity) => art_faded(cx, &track.album.cover, 44.0, radius::S, opacity),
        None => art(cx, &track.album.cover, 40.0, radius::S - 2.0),
    };
    let entry = button(
        row![cover, names(cx, track, false), gap().width(BUTTONS)]
            .spacing(space::M)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .on_press(Message::PlayFrom(TrackSource::Queue, index));
    let entry = match look.glass {
        Some(_) => entry
            .padding([space::XS + 1.0, space::S])
            .style(style::glass_row(pal)),
        None => entry
            .padding([space::XS, space::S])
            .style(style::row(pal, false)),
    };
    let action = |glyph, tip: &'static str, command| {
        icon_button_tip(
            cx,
            glyph,
            14.0,
            false,
            cx.t(tip),
            Some(Message::Player(command)),
        )
    };
    let next = (index != first).then(|| {
        let command = PlayerCommand::MoveInQueue {
            from: index,
            to: first,
        };
        action(Icon::ListStart, "menu.play_next", command)
    });
    let remove = action(
        Icon::X,
        "queue.remove",
        PlayerCommand::RemoveFromQueue(index),
    );
    let duration = text(format_time(u64::from(track.duration_secs) * 1000))
        .size(size::SMALL)
        .color(pal.muted);
    Row {
        id: track.id,
        title: ellipsize(&track.title, 36),
        content: hover_row(entry, duration, row![next, remove], space::S),
    }
}

/// The tracks after the current one, under `before`, scrolling: each can be dragged elsewhere.
pub fn upcoming<'a>(
    app: &'a App,
    cx: &Ctx<'a>,
    before: Vec<Element<'a>>,
    look: Look,
) -> Element<'a> {
    let pb = &app.playback;
    let first = pb.index.map_or(0, |i| i + 1);
    let rows: Vec<_> = app
        .up_next(look.shown)
        .map(|(index, track)| upcoming_row(cx, track, index, first, &look))
        .collect();
    let more = pb.queue.len().saturating_sub(first + rows.len());
    let more = (more > 0).then(|| {
        let more = cx.i18n.tf("queue.more", &[("n", &more.to_string())]);
        container(text(more).size(size::SMALL).color(cx.pal.faint))
            .padding(space::S)
            .into()
    });
    let content = Content {
        before,
        rows,
        after: more.into_iter().collect(),
        padding: look.padding,
        buttons: BUTTONS + space::S,
        quiet: look.glass.is_some(),
    };
    reorder(cx.pal, content, first, |from, to| {
        Message::Player(PlayerCommand::MoveInQueue { from, to })
    })
}

/// "Clear": takes out all that comes next. Nothing when there is nothing.
pub fn clear<'a>(app: &App, cx: &Ctx<'a>) -> Option<Element<'a>> {
    app.up_next(1).next()?;
    let clear = link(
        cx.pal,
        cx.t("queue.clear"),
        size::SMALL,
        cx.pal.muted,
        Message::Player(PlayerCommand::ClearUpcoming),
    );
    Some(with_tip(
        cx,
        clear.padding([space::XS, space::S]),
        cx.t("queue.clear_tip"),
    ))
}

pub fn panel_header<'a>(cx: &Ctx<'a>, title: &'a str, panel: Panel) -> Element<'a> {
    row![
        text(title).size(size::H3).font(BOLD).width(Length::Fill),
        icon_button(
            cx.pal,
            Icon::X,
            16.0,
            false,
            Some(Message::TogglePanel(panel))
        ),
    ]
    .align_y(Alignment::Center)
    .padding([space::L, space::L])
    .into()
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pb = &app.playback;
    let label = |key: &'static str| {
        text(cx.t(key))
            .size(size::SMALL)
            .font(SEMIBOLD)
            .color(cx.pal.muted)
            .width(Length::Fill)
    };
    let body: Element<'a> = if pb.queue.is_empty() {
        notice(
            cx,
            Icon::ListMusic,
            cx.t("queue.empty_title"),
            cx.t("queue.empty").to_owned(),
        )
    } else {
        let mut before = Vec::new();
        if let Some((i, t)) = pb.index.and_then(|i| Some((i, pb.queue.get(i)?))) {
            before.push(container(label("queue.now")).padding(space::S).into());
            before.push(playing(cx, t, i));
        }
        if let Some(clear) = clear(app, cx) {
            before.push(
                row![label("queue.next"), clear]
                    .align_y(Alignment::Center)
                    .padding(Padding {
                        top: space::XS,
                        right: 0.0,
                        bottom: space::XS,
                        left: space::S,
                    })
                    .into(),
            );
        }
        let look = Look {
            glass: None,
            shown: SHOWN,
            padding: Padding::from([0.0, space::S]),
        };
        upcoming(app, cx, before, look)
    };
    column![panel_header(cx, cx.t("player.queue"), Panel::Queue), body].into()
}
