//! Page header: large artwork over a gradient taken from the artwork's colour.
use crate::app::{Ctx, Element};
use crate::ui::style;
use crate::ui::theme::{layout, size, space, BLACK, SEMIBOLD};
use crate::ui::widgets::cover::art;
use dz_core::Picture;
use iced::widget::{column, container, row, text};
use iced::{Alignment, Length, Padding};

pub struct Header<'a> {
    pub picture: &'a Picture,
    pub round: bool,
    /// "Album", "Playlist"…
    pub kind: String,
    pub title: String,
    /// Under the title: artists, year, counts…
    pub meta: Element<'a>,
    /// Play, shuffle, ♥, ⋯ …
    pub actions: Element<'a>,
}

pub fn header<'a>(cx: &Ctx<'a>, h: Header<'a>) -> Element<'a> {
    let side = layout::HEADER_ART;
    let r = if h.round { side / 2.0 } else { 12.0 };
    let tint = cx
        .images
        .color(h.picture)
        .map(|c| cx.pal.tint(c))
        .unwrap_or(cx.pal.card);
    let title_size = if h.title.chars().count() > 26 {
        size::H1
    } else {
        size::DISPLAY
    };
    let info = column![
        text(h.kind).size(size::SMALL).font(SEMIBOLD),
        text(h.title).size(title_size).font(BLACK),
        h.meta,
    ]
    .spacing(space::S);
    column![
        container(
            row![art(cx, h.picture, side, r), info]
                .spacing(space::XL)
                .align_y(Alignment::End)
        )
        .width(Length::Fill)
        .padding(Padding {
            top: space::XXXL + space::XL,
            right: space::XXL,
            bottom: space::XL,
            left: space::XXL,
        })
        .style(style::header_gradient(cx.pal, tint)),
        container(h.actions).padding([space::M, space::XXL]),
    ]
    .into()
}

/// A dot-separated line of metadata.
pub fn meta_line<'a>(cx: &Ctx<'a>, lead: Option<Element<'a>>, parts: Vec<String>) -> Element<'a> {
    let mut r = row![].spacing(space::S).align_y(Alignment::Center);
    let has_lead = lead.is_some();
    if let Some(lead) = lead {
        r = r.push(lead);
    }
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 || has_lead {
            r = r.push(text("•").size(size::SMALL).color(cx.pal.muted));
        }
        r = r.push(text(part).size(size::BODY).color(cx.pal.muted));
    }
    r.into()
}
