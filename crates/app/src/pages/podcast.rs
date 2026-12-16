//! Podcast page: header and episodes.
use crate::app::{Ctx, Element};
use crate::ui::style;
use crate::ui::theme::{radius, size, space, SEMIBOLD};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::header::{header, meta_line, Header};
use crate::ui::widgets::{ellipsize, format_time};
use dz_core::Podcast;
use iced::widget::{column, container, row, text, Column};
use iced::{Alignment, Length};

pub fn view<'a>(cx: &Ctx<'a>, podcast: &'a Podcast) -> Element<'a> {
    let episodes = Column::with_children(podcast.episodes.iter().map(|e| {
        container(
            row![
                art(cx, &e.picture, 64.0, radius::S),
                column![
                    text(e.title.as_str()).size(size::LEAD).font(SEMIBOLD),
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
            ]
            .spacing(space::L)
            .align_y(Alignment::Center),
        )
        .padding(space::M)
        .style(style::card_box(cx.pal))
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
                actions: text(cx.i18n.count(
                    podcast.episodes.len(),
                    "count.episodes_one",
                    "count.episodes"
                ))
                .size(size::BODY)
                .color(cx.pal.muted)
                .into(),
            },
        ),
        container(episodes).padding([0.0, space::XXL]),
    ]
    .spacing(space::S)
    .into()
}
