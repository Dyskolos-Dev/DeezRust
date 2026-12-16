//! A titled, horizontally scrolling row of cards.
use crate::app::{Ctx, Element, Message};
use crate::ui::style;
use crate::ui::theme::{layout, size, space, BOLD};
use crate::ui::widgets::buttons::{icon_button, link};
use crate::ui::widgets::icons::Icon;
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{column, row, scrollable, space as gap, text};
use iced::{Alignment, Length};

/// How far an arrow scrolls: about three cards.
const STEP: f32 = 3.0 * (layout::CARD + 2.0 * layout::CARD_PADDING + space::XS);

/// The title identifies the carousel on its page, for the arrows.
pub fn section<'a>(
    cx: &Ctx<'a>,
    title: String,
    subtitle: Option<String>,
    cards: Vec<Element<'a>>,
    see_all: Option<Message>,
) -> Element<'a> {
    let id = format!("carousel-{title}");
    let mut head = row![column![text(title).size(size::H2).font(BOLD)]
        .push(subtitle.map(|s| text(s).size(size::BODY).color(cx.pal.muted)))
        .spacing(space::XXS)]
    .align_y(Alignment::End)
    .spacing(space::S)
    .padding([0.0, layout::CARD_PADDING])
    .push(gap().width(Length::Fill));
    if let Some(message) = see_all {
        head = head.push(link(
            cx.pal,
            cx.t("action.see_all"),
            size::SMALL + 0.5,
            cx.pal.muted,
            message,
        ));
    }
    // Short rows fit on any screen: no arrows.
    if cards.len() > 4 {
        for (glyph, step) in [(Icon::ChevronLeft, -STEP), (Icon::ChevronRight, STEP)] {
            let scroll = Message::ScrollCarousel(id.clone(), step);
            head = head.push(icon_button(cx.pal, glyph, 18.0, false, Some(scroll)));
        }
    }
    column![
        head,
        scrollable(
            row(cards)
                .spacing(space::XS)
                .padding(iced::Padding::default().bottom(space::M))
        )
        .id(id)
        .direction(Direction::Horizontal(
            Scrollbar::new().width(6).scroller_width(6).margin(2)
        ))
        .style(style::scroll(cx.pal))
        .width(Length::Fill),
    ]
    .spacing(space::M)
    .into()
}

/// How many cards of a grid to build: those down to a few screens below the view. More come as
/// the page scrolls.
pub fn cards_in_reach(cx: &Ctx<'_>) -> usize {
    const ROW: f32 = layout::CARD;
    // More than any window shows side by side.
    const PER_ROW: usize = 16;
    ((cx.scroll + 3_000.0) / ROW) as usize * PER_ROW
}

/// A wrapping grid of cards (library pages).
pub fn grid<'a>(cards: Vec<Element<'a>>) -> Element<'a> {
    row(cards)
        .spacing(space::XS)
        .wrap()
        .vertical_spacing(space::XS)
        .into()
}
