//! Form controls: toggles, segmented controls, sliders and settings rows.
use crate::app::{Ctx, Element, Message};
use crate::ui::style;
use crate::ui::theme::{size, space, SEMIBOLD};
use iced::widget::{button, column, container, row, slider, text, toggler};
use iced::{Alignment, Length};

/// A label (and optional description) on the left, a control on the right.
pub fn setting_row<'a>(
    cx: &Ctx<'a>,
    label: &'a str,
    description: Option<&'a str>,
    control: impl Into<Element<'a>>,
) -> Element<'a> {
    row![
        column![text(label).size(size::BODY + 0.5).font(SEMIBOLD)]
            .push(description.map(|d| text(d).size(size::SMALL + 0.5).color(cx.pal.muted)))
            .spacing(space::XXS)
            .width(Length::Fill),
        control.into(),
    ]
    .spacing(space::XL)
    .align_y(Alignment::Center)
    .padding([space::M, 0.0])
    .into()
}

/// An on/off switch; disabled when `on_toggle` is None.
pub fn toggle<'a>(
    cx: &Ctx<'a>,
    value: bool,
    on_toggle: Option<fn(bool) -> Message>,
) -> Element<'a> {
    toggler(value)
        .on_toggle_maybe(on_toggle)
        .size(22)
        .style(style::toggle(cx.pal))
        .into()
}

/// A labelled switch row.
pub fn toggle_row<'a>(
    cx: &Ctx<'a>,
    label: &'a str,
    description: Option<&'a str>,
    value: bool,
    on_toggle: Option<fn(bool) -> Message>,
) -> Element<'a> {
    setting_row(cx, label, description, toggle(cx, value, on_toggle))
}

/// One choice among a few, as a row of segments.
pub fn segmented<'a, T: Copy + PartialEq + 'a>(
    cx: &Ctx<'a>,
    options: Vec<(T, String)>,
    selected: T,
    on_select: impl Fn(T) -> Message + 'a,
) -> Element<'a> {
    let segments = options.into_iter().map(|(value, label)| {
        button(text(label).size(size::SMALL + 0.5).font(SEMIBOLD))
            .padding([space::XS + 2.0, space::M])
            .style(style::segment(cx.pal, value == selected))
            .on_press(on_select(value))
            .into()
    });
    container(row(segments).spacing(space::XXS))
        .padding(3)
        .style(style::segmented_track(cx.pal))
        .into()
}

/// A slider with the value printed next to it.
pub fn slider_row<'a>(
    cx: &Ctx<'a>,
    range: std::ops::RangeInclusive<f32>,
    value: f32,
    step: f32,
    width: f32,
    label: String,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a> {
    row![
        slider(range, value, on_change)
            .step(step)
            .width(width)
            .style(style::slider(cx.pal, true)),
        container(text(label).size(size::SMALL + 0.5).color(cx.pal.muted))
            .width(56)
            .align_x(Alignment::End),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .into()
}

/// A rounded card grouping settings rows.
pub fn group<'a>(cx: &Ctx<'a>, title: &'a str, rows: Vec<Element<'a>>) -> Element<'a> {
    column![
        text(title).size(size::H3).font(SEMIBOLD),
        container(column(rows))
            .padding([space::XS, space::XL])
            .width(Length::Fill)
            .style(style::card_box(cx.pal)),
    ]
    .spacing(space::M)
    .into()
}
