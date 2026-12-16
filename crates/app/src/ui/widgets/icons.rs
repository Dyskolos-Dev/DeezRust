//! Lucide icons, from the icon font bundled in the binary, plus filled versions of a few of
//! them (the font only has outlines).
pub use lucide_icons::Icon;

use iced::widget::{svg, text, Svg, Text};
use iced::{Color, Font};
use std::sync::LazyLock;

pub const LUCIDE: Font = Font::with_name("lucide");

/// One icon glyph at `size` pixels.
pub fn icon<'a>(glyph: Icon, size: f32) -> Text<'a> {
    text(char::from(glyph).to_string())
        .font(LUCIDE)
        .size(size)
        .line_height(1.0)
        .shaping(text::Shaping::Basic)
}

/// Solid glyphs, for play/pause and the active ♥.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Solid {
    Play,
    Pause,
    Heart,
}

fn solid_handle(paths: &str) -> svg::Handle {
    let document = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="black" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{paths}</svg>"#
    );
    svg::Handle::from_memory(document.into_bytes())
}

static PLAY: LazyLock<svg::Handle> =
    LazyLock::new(|| solid_handle(r#"<path d="M7 4.5v15l12-7.5z"/>"#));
static PAUSE: LazyLock<svg::Handle> = LazyLock::new(|| {
    solid_handle(
        r#"<rect x="6.5" y="5" width="3" height="14" rx="0.5"/><rect x="14.5" y="5" width="3" height="14" rx="0.5"/>"#,
    )
});
static HEART: LazyLock<svg::Handle> = LazyLock::new(|| {
    solid_handle(
        r#"<path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/>"#,
    )
});

/// One filled glyph; unlike [`icon`], it does not inherit the text colour.
pub fn solid<'a>(glyph: Solid, size: f32, color: Color) -> Svg<'a> {
    let handle: &svg::Handle = match glyph {
        Solid::Play => &PLAY,
        Solid::Pause => &PAUSE,
        Solid::Heart => &HEART,
    };
    svg(handle.clone())
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
}
