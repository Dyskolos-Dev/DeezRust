//! Page header: large artwork over a gradient taken from the artwork's colour, and the tools
//! beside a list's actions: how it is sorted, what it is filtered by.
use crate::app::{Ctx, Element, Message, SortList, TrackSource, TRACK_FILTER};
use crate::ui::style;
use crate::ui::theme::{layout, radius, size, space, BLACK, FONT, SEMIBOLD};
use crate::ui::widgets::buttons::icon_button_tip;
use crate::ui::widgets::context_menu::{self, dropdown};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::icons::{icon, Icon, LUCIDE};
use dz_core::settings::{SortKey, SortOrder};
use dz_core::Picture;
use iced::widget::{button, column, container, row, text, text_input};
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

/// The name of `key` in the sort menu of `list`.
pub fn sort_label(list: SortList, key: SortKey) -> &'static str {
    let tracks = matches!(list, SortList::Tracks | SortList::Favourites);
    match key {
        SortKey::Default if list == SortList::Tracks => "sort.playlist_order",
        SortKey::Default => "sort.recent",
        SortKey::Added => "sort.added",
        SortKey::Title if tracks => "sort.title",
        SortKey::Title => "sort.name",
        SortKey::Artist => "sort.artist",
        SortKey::Album => "sort.album",
        SortKey::Duration => "sort.duration",
        SortKey::Release => "sort.release",
        SortKey::Tracks => "sort.track_count",
    }
}

/// The arrow of an order: narrow to wide going down when ascending (A to Z, oldest first).
fn direction(cx: &Ctx<'_>, order: SortOrder) -> (Icon, &'static str) {
    if order.descending {
        (Icon::ArrowDownWideNarrow, cx.t("sort.descending"))
    } else {
        (Icon::ArrowDownNarrowWide, cx.t("sort.ascending"))
    }
}

/// One order of the sort menu: the chosen one in bold with its arrow (choosing it again turns
/// it around).
fn sort_entry<'a>(cx: &Ctx<'a>, list: SortList, order: SortOrder, key: SortKey) -> Element<'a> {
    let chosen = key == order.key;
    let mark: Element<'a> = if chosen {
        icon(direction(cx, order).0, 16.0)
            .color(cx.pal.accent)
            .into()
    } else {
        iced::widget::space().width(16).into()
    };
    button(
        row![
            mark,
            text(cx.t(sort_label(list, key)))
                .size(size::BODY)
                .color(cx.pal.text)
                .font(if chosen { SEMIBOLD } else { FONT })
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::S, space::M])
    .style(style::menu_item(cx.pal, false))
    .on_press(Message::Sort(list, key))
    .into()
}

/// How `list` is ordered: a pill naming the order, which opens the choice of orders, and an
/// arrow that turns it around.
pub fn sort_menu<'a>(cx: &Ctx<'a>, list: SortList, order: SortOrder) -> Element<'a> {
    let c = *cx;
    let pal = cx.pal;
    let pill = container(
        row![
            icon(Icon::ArrowUpDown, 15.0).color(pal.muted),
            text(cx.t(sort_label(list, order.key)))
                .size(size::BODY)
                .font(SEMIBOLD)
                .color(pal.text)
                .wrapping(text::Wrapping::None),
            icon(Icon::ChevronDown, 14.0).color(pal.muted),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center),
    )
    .padding([space::S, space::M + 2.0])
    .style(style::filled(pal.card, radius::PILL));
    let menu = dropdown(pill, move || {
        let items = list
            .keys()
            .iter()
            .map(|&key| sort_entry(&c, list, order, key))
            .collect();
        context_menu::panel(&c, Some(c.t("sort.by").to_owned()), items, 240.0)
    });
    let (glyph, tip) = direction(cx, order);
    let flip = icon_button_tip(cx, glyph, 18.0, false, tip, Some(Message::FlipSort(list)));
    row![menu, flip]
        .spacing(space::XS)
        .align_y(Alignment::Center)
        .into()
}

/// The filter of a track list: keeps the tracks whose title, artists or album hold what is
/// typed (Ctrl+F comes here).
pub fn track_filter<'a>(cx: &Ctx<'a>, source: TrackSource, value: &str) -> Element<'a> {
    text_input(cx.t("filter.placeholder"), value)
        .id(TRACK_FILTER)
        .on_input(move |text| Message::FilterTracks(source.clone(), text))
        .icon(text_input::Icon {
            font: LUCIDE,
            code_point: char::from(Icon::ListFilter),
            size: Some(15.into()),
            spacing: 8.0,
            side: text_input::Side::Left,
        })
        .padding([space::S, space::M + 2.0])
        .size(size::BODY)
        .width(220)
        .style(style::input(cx.pal))
        .into()
}

/// The sort menu, and the filter when there is one, at the right end of a row of actions.
pub fn with_tools<'a>(actions: Element<'a>, tools: Vec<Element<'a>>) -> Element<'a> {
    row![actions, iced::widget::space().width(Length::Fill)]
        .extend(tools)
        .spacing(space::M)
        .align_y(Alignment::Center)
        .into()
}
