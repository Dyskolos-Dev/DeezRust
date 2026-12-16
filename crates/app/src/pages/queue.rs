//! Queue panel: the current track and what comes next.
use crate::app::{App, Ctx, Element, Message, Panel, TrackSource};
use crate::backend::PlayerCommand;
use crate::pages::notice;
use crate::ui::style;
use crate::ui::theme::{radius, size, space, BOLD, SEMIBOLD};
use crate::ui::widgets::buttons::icon_button;
use crate::ui::widgets::cover::art;
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::track_row::playing_bars;
use crate::ui::widgets::{ellipsize, format_time};
use dz_core::Track;
use iced::widget::{button, column, container, row, scrollable, text, Column};
use iced::{Alignment, Length};

/// Tracks listed after the current one.
const SHOWN: usize = 100;

fn entry<'a>(cx: &Ctx<'a>, track: &'a Track, index: usize, current: bool) -> Element<'a> {
    let pal = cx.pal;
    let mut r = row![
        art(cx, &track.album.cover, 40.0, radius::S - 2.0),
        column![
            text(ellipsize(&track.title, 30))
                .size(size::BODY)
                .font(SEMIBOLD)
                .color(if current { pal.accent_text } else { pal.text })
                .wrapping(text::Wrapping::None),
            text(ellipsize(&track.artist_names(), 34))
                .size(size::SMALL)
                .color(pal.muted)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);
    if current {
        r = r.push(playing_bars(cx));
    } else {
        r = r
            .push(
                text(format_time(u64::from(track.duration_secs) * 1000))
                    .size(size::SMALL)
                    .color(pal.muted),
            )
            .push(icon_button(
                pal,
                Icon::X,
                14.0,
                false,
                Some(Message::Player(PlayerCommand::RemoveFromQueue(index))),
            ));
    }
    button(r)
        .width(Length::Fill)
        .padding([space::XS, space::S])
        .style(style::row(pal, false))
        .on_press(Message::PlayFrom(TrackSource::Queue, index))
        .into()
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
        container(
            text(cx.t(key))
                .size(size::SMALL)
                .font(SEMIBOLD)
                .color(cx.pal.muted),
        )
        .padding([space::S, space::S])
    };
    let body: Element<'a> = if pb.queue.is_empty() {
        notice(
            cx,
            Icon::ListMusic,
            cx.t("queue.empty_title"),
            cx.t("queue.empty").to_owned(),
        )
    } else {
        let mut col = Column::new().spacing(space::XXS);
        if let Some(i) = pb.index {
            if let Some(t) = pb.queue.get(i) {
                col = col.push(label("queue.now")).push(entry(cx, t, i, true));
            }
        }
        let start = pb.index.map(|i| i + 1).unwrap_or(0);
        if start < pb.queue.len() {
            col = col.push(label("queue.next"));
            col = col.extend(
                pb.queue
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take(SHOWN)
                    .map(|(i, t)| entry(cx, t, i, false)),
            );
            let more = (pb.queue.len() - start).saturating_sub(SHOWN);
            if more > 0 {
                let more = cx.i18n.tf("queue.more", &[("n", &more.to_string())]);
                col = col.push(
                    container(text(more).size(size::SMALL).color(cx.pal.faint)).padding(space::S),
                );
            }
        }
        scrollable(container(col).padding([0.0, space::S]))
            .direction(style::slim())
            .height(Length::Fill)
            .style(style::scroll(cx.pal))
            .into()
    };
    column![panel_header(cx, cx.t("player.queue"), Panel::Queue), body].into()
}
