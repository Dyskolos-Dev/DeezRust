//! Artwork and cover cards.
use crate::app::{Collection, Ctx, Element, Message};
use crate::route::Route;
use crate::ui::style;
use crate::ui::theme::{alpha, layout, radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::fab;
use crate::ui::widgets::ellipsize;
use crate::ui::widgets::icons::{icon, Icon};
use dz_core::{Item, Picture};
use iced::widget::{button, column, container, hover, image, text};
use iced::{Alignment, ContentFit, Length};

/// The picture if it is loaded, a tinted placeholder with a music note otherwise.
pub fn art<'a>(cx: &Ctx<'a>, picture: &Picture, side: f32, r: f32) -> Element<'a> {
    match cx.images.get(picture) {
        Some(handle) => image(handle.clone())
            .width(side)
            .height(side)
            .content_fit(ContentFit::Cover)
            .border_radius(r)
            .into(),
        None => container(icon(Icon::Music, side * 0.3).color(alpha(cx.pal.muted, 0.5)))
            .center(side)
            .style(style::filled(cx.pal.card, r))
            .into(),
    }
}

/// What a card opens and plays.
pub struct CardTarget {
    pub open: Option<Message>,
    pub play: Option<Message>,
    pub round: bool,
}

pub fn target(item: &Item) -> CardTarget {
    let (open, play, round) = match item {
        Item::Album(a) => (
            Some(Route::Album(a.id)),
            Some(Collection::Album(a.id)),
            false,
        ),
        Item::Artist(a) => (
            Some(Route::Artist(a.id)),
            Some(Collection::Artist(a.id)),
            true,
        ),
        Item::Playlist(p) => (
            Some(Route::Playlist(p.id)),
            Some(Collection::Playlist(p.id)),
            false,
        ),
        Item::Podcast(p) => (Some(Route::Podcast(p.id)), None, false),
        Item::Mix(m) => (None, Some(Collection::Mix(m.id.clone())), false),
        Item::Track(t) => (Some(Route::Album(t.album.id)), None, false),
        Item::Episode(e) => (Some(Route::Podcast(e.podcast_id)), None, false),
    };
    let play = play.map(|c| Message::PlayCollection(c, false));
    CardTarget {
        open: open.map(Message::Navigate).or_else(|| play.clone()),
        play,
        round,
    }
}

/// Title and subtitle of an item, as cards show them.
pub fn labels(cx: &Ctx<'_>, item: &Item) -> (String, String) {
    match item {
        Item::Track(t) => (t.title.clone(), t.artist_names()),
        Item::Album(a) => (
            a.title.clone(),
            a.artists
                .first()
                .map(|r| r.name.clone())
                .unwrap_or_default(),
        ),
        Item::Artist(a) => (a.name.clone(), cx.t("kind.artist").to_owned()),
        Item::Playlist(p) => (
            p.title.clone(),
            cx.i18n
                .count(p.track_count as usize, "count.tracks_one", "count.tracks"),
        ),
        Item::Podcast(p) => (p.title.clone(), cx.t("kind.podcast").to_owned()),
        Item::Episode(e) => (e.title.clone(), cx.t("kind.episode").to_owned()),
        Item::Mix(m) => (m.title.clone(), m.subtitle.clone().unwrap_or_default()),
    }
}

/// A cover card: artwork, title, subtitle; a play button appears on hover.
pub fn card<'a>(
    cx: &Ctx<'a>,
    picture: &Picture,
    title: String,
    subtitle: String,
    target: CardTarget,
) -> Element<'a> {
    let side = layout::CARD;
    let r = if target.round { side / 2.0 } else { radius::M };
    let artwork = art(cx, picture, side, r);
    let artwork: Element<'a> = match target.play {
        Some(play) => hover(
            artwork,
            container(fab(cx.pal, false, 46.0, play))
                .width(side)
                .height(side)
                .align_x(Alignment::End)
                .align_y(Alignment::End)
                .padding(space::S),
        ),
        None => artwork,
    };
    let title_align = if target.round {
        Alignment::Center
    } else {
        Alignment::Start
    };
    let body = column![
        artwork,
        column![
            text(ellipsize(&title, 22))
                .size(size::BODY)
                .font(SEMIBOLD)
                .wrapping(text::Wrapping::None),
            text(ellipsize(&subtitle, 26))
                .size(size::SMALL)
                .color(cx.pal.muted)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(space::XXS)
        .width(Length::Fill)
        .align_x(title_align),
    ]
    .spacing(space::S + 2.0)
    .align_x(title_align)
    .width(side);
    button(body)
        .padding(layout::CARD_PADDING)
        .style(style::card(cx.pal))
        .on_press_maybe(target.open)
        .into()
}

/// A card for any catalogue item.
pub fn item_card<'a>(cx: &Ctx<'a>, item: &Item) -> Element<'a> {
    let (title, subtitle) = labels(cx, item);
    card(
        cx,
        crate::app::item_picture(item),
        title,
        subtitle,
        target(item),
    )
}
