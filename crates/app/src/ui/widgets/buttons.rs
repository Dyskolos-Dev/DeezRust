//! Buttons: icon buttons, primary/secondary actions, the round play button and text links.
use crate::app::{Ctx, Element, Message};
use crate::ui::style;
use crate::ui::theme::{size, space, Pal, SEMIBOLD};
use crate::ui::widgets::icons::{icon, solid, Icon, Solid};
use iced::widget::{button, container, row, text, tooltip, Button};
use iced::{Alignment, Color, Length};

/// A round icon-only button; `on` highlights it with the accent (toggles).
pub fn icon_button<'a>(
    pal: Pal,
    glyph: Icon,
    glyph_size: f32,
    on: bool,
    message: Option<Message>,
) -> Button<'a, Message> {
    let side = glyph_size + space::M + 4.0;
    button(container(icon(glyph, glyph_size)).center(side))
        .padding(0)
        .style(style::icon(pal, on))
        .on_press_maybe(message)
}

/// An icon button with a tooltip.
pub fn icon_button_tip<'a>(
    cx: &Ctx<'a>,
    glyph: Icon,
    glyph_size: f32,
    on: bool,
    tip: &'a str,
    message: Option<Message>,
) -> Element<'a> {
    with_tip(cx, icon_button(cx.pal, glyph, glyph_size, on, message), tip)
}

pub fn with_tip<'a>(cx: &Ctx<'a>, content: impl Into<Element<'a>>, tip: &'a str) -> Element<'a> {
    tooltip(
        content,
        container(text(tip).size(size::SMALL)).padding([space::XS, space::S]),
        tooltip::Position::Top,
    )
    .gap(6)
    .style(style::elevated(cx.pal))
    .into()
}

fn labelled<'a>(glyph: Option<Icon>, label: String, color: Option<Color>) -> Element<'a> {
    let mut content = row![].spacing(space::S).align_y(Alignment::Center);
    if let Some(g) = glyph {
        content = content.push(icon(g, 16.0).color_maybe(color));
    }
    content
        .push(text(label).size(size::BODY).font(SEMIBOLD))
        .into()
}

/// Filled accent button.
pub fn primary<'a>(
    pal: Pal,
    glyph: Option<Icon>,
    label: impl Into<String>,
    message: Option<Message>,
) -> Button<'a, Message> {
    button(labelled(glyph, label.into(), None))
        .padding([space::S + 2.0, space::XL])
        .style(style::primary(pal))
        .on_press_maybe(message)
}

/// Outlined button.
pub fn secondary<'a>(
    pal: Pal,
    glyph: Option<Icon>,
    label: impl Into<String>,
    message: Option<Message>,
) -> Button<'a, Message> {
    button(labelled(glyph, label.into(), None))
        .padding([space::S + 2.0, space::L + 2.0])
        .style(style::secondary(pal))
        .on_press_maybe(message)
}

/// Outlined red button for destructive actions.
pub fn danger<'a>(
    pal: Pal,
    glyph: Option<Icon>,
    label: impl Into<String>,
    message: Option<Message>,
) -> Button<'a, Message> {
    button(labelled(glyph, label.into(), Some(pal.danger)))
        .padding([space::S + 2.0, space::L + 2.0])
        .style(style::danger(pal))
        .on_press_maybe(message)
}

/// A full-width button with a centred label (forms); `main` fills it with the accent.
pub fn wide<'a>(
    pal: Pal,
    main: bool,
    glyph: Icon,
    label: &'a str,
    message: Option<Message>,
) -> Element<'a> {
    let content = container(labelled(Some(glyph), label.to_owned(), None)).center_x(Length::Fill);
    button(content)
        .width(Length::Fill)
        .padding([space::M, space::L])
        .style(if main {
            style::primary(pal)
        } else {
            style::secondary(pal)
        })
        .on_press_maybe(message)
        .into()
}

/// ♥: outlined, or filled with the accent for a favourite.
pub fn heart<'a>(pal: Pal, track: &dz_core::Track, favourite: bool) -> Element<'a> {
    let message = Message::ToggleFavourite(track.clone());
    if !favourite {
        return icon_button(pal, Icon::Heart, 16.0, false, Some(message)).into();
    }
    button(container(solid(Solid::Heart, 16.0, pal.accent)).center(32))
        .padding(0)
        .style(style::icon(pal, true))
        .on_press(message)
        .into()
}

/// The big round accent play/pause button.
pub fn fab<'a>(pal: Pal, playing: bool, diameter: f32, message: Message) -> Button<'a, Message> {
    let glyph = if playing { Solid::Pause } else { Solid::Play };
    button(container(solid(glyph, diameter * 0.42, pal.on_accent)).center(diameter))
        .padding(0)
        .style(style::fab(pal))
        .on_press(message)
}

/// Text that navigates somewhere.
pub fn link<'a>(
    pal: Pal,
    label: impl Into<String>,
    text_size: f32,
    color: Color,
    message: Message,
) -> Button<'a, Message> {
    button(
        text(label.into())
            .size(text_size)
            .wrapping(text::Wrapping::None),
    )
    .padding(0)
    .style(style::link(pal, color))
    .on_press(message)
}

/// Comma-separated artist links.
pub fn artist_links<'a>(
    cx: &Ctx<'a>,
    artists: &'a [dz_core::ArtistRef],
    text_size: f32,
    color: Color,
) -> Element<'a> {
    let mut r = row![].align_y(Alignment::Center);
    for (i, artist) in artists.iter().enumerate() {
        if i > 0 {
            r = r.push(text(", ").size(text_size).color(color));
        }
        r = r.push(link(
            cx.pal,
            artist.name.as_str(),
            text_size,
            color,
            Message::Navigate(crate::route::Route::Artist(artist.id)),
        ));
    }
    container(r).width(Length::Shrink).clip(true).into()
}
