//! Lyrics panel: synced lines, the current one highlighted and kept in view.
use crate::app::{App, Ctx, Element, Loadable, Message, Panel, LYRICS_SCROLL};
use crate::backend::PlayerCommand;
use crate::pages::notice;
use crate::pages::queue::panel_header;
use crate::ui::style;
use crate::ui::theme::{alpha, size, space, BOLD};
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::skeleton;
use dz_core::LyricLine;
use iced::widget::{button, column, container, scrollable, text, Column};
use iced::{Length, Padding};

const LINE: f32 = 27.0;
const GAP: f32 = 18.0;
/// Characters that surely fit on one line of the panel.
const LINE_CHARS: usize = 25;

/// The height given to one lyric: fixed from its text rather than measured, so that
/// [`offset`] knows where each one is.
fn row_height(line: &LyricLine) -> f32 {
    let rows = line.text.chars().count().div_ceil(LINE_CHARS).max(1);
    rows as f32 * LINE + GAP
}

/// Where the line `index` starts in the panel.
pub fn offset(lines: &[LyricLine], index: usize) -> f32 {
    space::XL + lines.iter().take(index).map(row_height).sum::<f32>()
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let lyrics = app
        .playback
        .track
        .as_ref()
        .and_then(|t| app.lyrics.get(&t.id));
    let body: Element<'a> = match lyrics {
        None | Some(Loadable::Loading) => container(skeleton::rows(cx, 8)).padding(space::L).into(),
        Some(Loadable::Failed(e)) => notice(cx, Icon::CircleAlert, cx.t("error.title"), e.clone()),
        Some(Loadable::Loaded(None)) => notice(
            cx,
            Icon::MicVocal,
            cx.t("lyrics.none_title"),
            cx.t("lyrics.none").to_owned(),
        ),
        Some(Loadable::Loaded(Some(l))) if l.synced.is_empty() => scrollable(
            container(
                text(l.plain.clone().unwrap_or_default())
                    .size(size::H3)
                    .line_height(1.5),
            )
            .padding(space::XL),
        )
        .id(LYRICS_SCROLL)
        .direction(style::slim())
        .height(Length::Fill)
        .style(style::scroll(pal))
        .into(),
        Some(Loadable::Loaded(Some(l))) => {
            let current = app.current_lyric_line();
            let lines = l.synced.iter().enumerate().map(|(i, line)| {
                let color = match current {
                    Some(c) if c == i => pal.text,
                    Some(c) if i < c => alpha(pal.text, 0.55),
                    _ => alpha(pal.text, 0.28),
                };
                let label = if line.text.is_empty() {
                    "♪"
                } else {
                    line.text.as_str()
                };
                button(
                    container(
                        text(label)
                            .size(size::H3 + 2.0)
                            .line_height(iced::Pixels(LINE))
                            .font(BOLD)
                            .color(color),
                    )
                    .height(row_height(line))
                    .align_y(iced::Alignment::Center),
                )
                .width(Length::Fill)
                .padding([0.0, space::S])
                .style(style::ghost(pal, 8.0))
                .on_press(Message::Player(PlayerCommand::Seek(line.start_ms)))
                .into()
            });
            let mut col = Column::with_children(lines);
            if let Some(copyright) = &l.copyright {
                col = col.push(
                    container(text(copyright.as_str()).size(size::SMALL).color(pal.faint))
                        .padding([space::L, space::S]),
                );
            }
            scrollable(container(col).padding(Padding {
                top: space::XL,
                right: space::L,
                bottom: 240.0,
                left: space::L,
            }))
            .id(LYRICS_SCROLL)
            .direction(style::slim())
            .height(Length::Fill)
            .style(style::scroll(pal))
            .into()
        }
    };
    column![panel_header(cx, cx.t("player.lyrics"), Panel::Lyrics), body].into()
}
