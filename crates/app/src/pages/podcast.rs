//! Podcast page: header and episodes.
use crate::app::{Ctx, Element, Message, TrackSource};
use crate::backend::{episode_track, is_episode, PlayerCommand};
use crate::ui::style;
use crate::ui::theme::{radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::{fab, icon_button_tip};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::header::{header, meta_line, Header};
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::track_row::playing_bars;
use crate::ui::widgets::{ellipsize, format_time};
use dz_core::Podcast;
use iced::widget::{button, column, container, row, text, Column};
use iced::{Alignment, Length};

pub fn view<'a>(cx: &Ctx<'a>, podcast: &'a Podcast) -> Element<'a> {
    let source = TrackSource::Podcast(podcast.id);
    let episodes = Column::with_children(podcast.episodes.iter().enumerate().map(|(i, e)| {
        let track = episode_track(e, &podcast.title);
        let current = is_episode(&track) && cx.current == Some(track.id);
        let playing = current.then(|| playing_bars(cx));
        button(
            row![
                art(cx, &e.picture, 64.0, radius::S),
                column![
                    text(e.title.as_str())
                        .size(size::LEAD)
                        .font(SEMIBOLD)
                        .color(if current {
                            cx.pal.accent_text
                        } else {
                            cx.pal.text
                        }),
                    text(ellipsize(e.description.as_deref().unwrap_or(""), 140))
                        .size(size::SMALL + 0.5)
                        .color(cx.pal.muted),
                    meta_line(
                        cx,
                        None,
                        vec![
                            e.release_date.clone().unwrap_or_default(),
                            format_time(u64::from(e.duration_secs) * 1000),
                        ],
                    ),
                ]
                .spacing(space::XS)
                .width(Length::Fill),
                playing,
                icon_button_tip(
                    cx,
                    Icon::ListEnd,
                    18.0,
                    false,
                    cx.t("menu.add_to_queue"),
                    Some(Message::Player(PlayerCommand::Enqueue(vec![track]))),
                ),
            ]
            .spacing(space::L)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(space::M)
        .style(style::card(cx.pal))
        .on_press(Message::PlayFrom(source.clone(), i))
        .into()
    }))
    .spacing(space::S);
    column![
        header(
            cx,
            Header {
                picture: &podcast.picture,
                round: false,
                kind: cx.t("kind.podcast").to_owned(),
                title: podcast.title.clone(),
                meta: text(podcast.description.clone().unwrap_or_default())
                    .size(size::BODY)
                    .color(cx.pal.muted)
                    .into(),
                actions: row![
                    (!podcast.episodes.is_empty()).then(|| {
                        fab(
                            cx.pal,
                            false,
                            56.0,
                            Message::PlayFrom(TrackSource::Podcast(podcast.id), 0),
                        )
                    }),
                    text(cx.i18n.count(
                        podcast.episodes.len(),
                        "count.episodes_one",
                        "count.episodes"
                    ))
                    .size(size::BODY)
                    .color(cx.pal.muted),
                ]
                .spacing(space::L)
                .align_y(Alignment::Center)
                .into(),
            },
        ),
        container(episodes).padding([0.0, space::XXL]),
    ]
    .spacing(space::S)
    .into()
}
