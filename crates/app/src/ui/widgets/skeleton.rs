//! Placeholder shapes shown while data loads; they pulse when animations are on.
use crate::app::{Ctx, Element};
use crate::ui::style;
use crate::ui::theme::{alpha, layout, radius, space};
use iced::widget::{column, container, row, space as gap};
use iced::{Length, Padding};

fn shade(cx: &Ctx<'_>) -> iced::Color {
    let pulse = if cx.animations {
        0.5 + 0.5 * (cx.phase * std::f32::consts::TAU / 1.4).sin()
    } else {
        0.5
    };
    alpha(cx.pal.muted, 0.10 + 0.08 * pulse)
}

/// One rounded block.
pub fn block<'a>(cx: &Ctx<'a>, width: impl Into<Length>, height: f32, r: f32) -> Element<'a> {
    container(gap())
        .width(width)
        .height(height)
        .style(style::filled(shade(cx), r))
        .into()
}

/// A row of card placeholders.
pub fn cards<'a>(cx: &Ctx<'a>, count: usize) -> Element<'a> {
    row((0..count).map(|_| {
        column![
            block(cx, layout::CARD, layout::CARD, radius::M),
            block(cx, layout::CARD * 0.8, 12.0, radius::S),
            block(cx, layout::CARD * 0.5, 10.0, radius::S),
        ]
        .spacing(space::S)
        .padding(layout::CARD_PADDING)
        .into()
    }))
    .spacing(space::S)
    .into()
}

/// Track row placeholders.
pub fn rows<'a>(cx: &Ctx<'a>, count: usize) -> Element<'a> {
    column((0..count).map(|i| {
        row![
            block(cx, 40, 40.0, radius::S),
            column![
                block(cx, Length::FillPortion(3 + (i % 3) as u16), 12.0, radius::S),
                block(cx, Length::FillPortion(2), 10.0, radius::S),
            ]
            .spacing(space::S)
            .width(Length::Fill),
            block(cx, 40, 10.0, radius::S),
        ]
        .spacing(space::M)
        .align_y(iced::Alignment::Center)
        .padding(Padding::from([space::S, space::M]))
        .into()
    }))
    .spacing(space::XS)
    .into()
}

/// A whole page: header block and a few sections.
pub fn page<'a>(cx: &Ctx<'a>) -> Element<'a> {
    column![
        row![
            block(cx, layout::HEADER_ART, layout::HEADER_ART, radius::L),
            column![
                block(cx, 80, 12.0, radius::S),
                block(cx, 360, 42.0, radius::M),
                block(cx, 220, 14.0, radius::S),
            ]
            .spacing(space::M)
        ]
        .spacing(space::XL)
        .align_y(iced::Alignment::End),
        rows(cx, 8),
    ]
    .spacing(space::XXL)
    // Same place as the real header, below the floating top bar.
    .padding(Padding::new(space::XXL).top(space::XXXL + space::XL))
    .into()
}
