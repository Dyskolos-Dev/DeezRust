//! Artwork and cover cards.
use crate::app::{Collection, Ctx, Element, Message};
use crate::backend::{episode_track, PlayerCommand};
use crate::images::Detail;
use crate::route::Route;
use crate::ui::brand;
use crate::ui::style;
use crate::ui::theme::{alpha, layout, radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::fab;
use crate::ui::widgets::ellipsize;
use crate::ui::widgets::icons::{icon, Icon};
use dz_core::{Item, Picture, Track};
use dz_deezer::MixKind;
use iced::widget::{button, column, container, hover, image, sensor, text};
use iced::{Alignment, ContentFit, Length};

/// Pictures this close to the view (in pixels) load ahead of it.
const AHEAD: f32 = 600.0;

/// The picture if it is loaded, a tinted placeholder with a music note otherwise; it loads once
/// it is about to be seen.
pub fn art<'a>(cx: &Ctx<'a>, picture: &Picture, side: f32, r: f32) -> Element<'a> {
    art_faded(cx, picture, side, r, 1.0)
}

/// [`art`] seen through `opacity` (0 to 1), for views that fade in.
pub fn art_faded<'a>(
    cx: &Ctx<'a>,
    picture: &Picture,
    side: f32,
    r: f32,
    opacity: f32,
) -> Element<'a> {
    let detail = Detail::for_side(side);
    let (content, loaded): (Element<'a>, bool) = match cx.images.get(picture, detail) {
        Some((handle, exact)) => (
            image(handle.clone())
                .width(side)
                .height(side)
                .content_fit(ContentFit::Cover)
                .border_radius(r)
                .opacity(opacity)
                .into(),
            exact,
        ),
        // No cover at all: the logo. Still loading: the quiet music note.
        None if picture.md5.is_empty() => (brand::cover_placeholder(cx.pal, side, r), true),
        None => (
            container(icon(Icon::Music, side * 0.3).color(alpha(cx.pal.muted, 0.5)))
                .center(side)
                .style(style::filled(cx.pal.card, r))
                .into(),
            false,
        ),
    };
    if loaded {
        return content;
    }
    let wanted = picture.clone();
    sensor(content)
        .key((picture.md5.clone(), cx.images.attempt))
        .anticipate(AHEAD)
        .on_show(move |_| Message::WantPicture(wanted.clone(), detail))
        .into()
}

/// What a card opens and plays.
pub struct CardTarget {
    pub open: Option<Message>,
    pub play: Option<Message>,
    pub round: bool,
}

pub fn target(item: &Item) -> CardTarget {
    let collection = |c| Some(Message::PlayCollection(c, false));
    let single = |track: Track| {
        Some(Message::Player(PlayerCommand::Play {
            tracks: vec![track],
            start: 0,
            mix: None,
        }))
    };
    let (open, play) = match item {
        Item::Album(a) => (
            Some(Route::Album(a.id)),
            collection(Collection::Album(a.id)),
        ),
        Item::Artist(a) => (
            Some(Route::Artist(a.id)),
            collection(Collection::Artist(a.id)),
        ),
        Item::Playlist(p) => (
            Some(Route::Playlist(p.id)),
            collection(Collection::Playlist(p.id)),
        ),
        Item::Podcast(p) => (Some(Route::Podcast(p.id)), None),
        // A tile that opens a page (a genre, a mood) rather than plays.
        Item::Mix(m) => match m.id.strip_prefix("page:") {
            Some(target) => (
                Some(Route::Channel {
                    target: target.to_owned(),
                    title: m.title.clone(),
                }),
                None,
            ),
            None => (None, collection(Collection::Mix(m.id.clone()))),
        },
        Item::Track(t) => (Some(Route::Album(t.album.id)), single(t.clone())),
        Item::Episode(e) => (
            Some(Route::Podcast(e.podcast_id)),
            single(episode_track(e, "")),
        ),
    };
    CardTarget {
        open: open.map(Message::Navigate).or_else(|| play.clone()),
        play,
        round: matches!(item, Item::Artist(_)),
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

/// True for the user's Flow and its moods / genres, which wear [`brand::flow_cover`] whatever
/// picture Deezer gives them.
pub fn is_flow(item: &Item) -> bool {
    matches!(item, Item::Mix(m) if is_flow_id(&m.id))
}

/// True for the id of Flow or of one of its moods / genres.
pub fn is_flow_id(mix: &str) -> bool {
    matches!(MixKind::parse(mix), Some(MixKind::Flow { .. }))
}

/// An item's artwork: its picture, or Flow's own cover.
pub fn item_art<'a>(cx: &Ctx<'a>, item: &Item, side: f32, r: f32) -> Element<'a> {
    if is_flow(item) {
        brand::flow_cover(side, r, cx.flow_drift)
    } else {
        art(cx, crate::app::item_picture(item), side, r)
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
    let r = card_radius(&target);
    framed(
        cx,
        art(cx, picture, layout::CARD, r),
        title,
        subtitle,
        target,
    )
}

fn card_radius(target: &CardTarget) -> f32 {
    if target.round {
        layout::CARD / 2.0
    } else {
        radius::M
    }
}

/// [`card`] around any artwork, [`layout::CARD`] square.
fn framed<'a>(
    cx: &Ctx<'a>,
    artwork: Element<'a>,
    title: String,
    subtitle: String,
    target: CardTarget,
) -> Element<'a> {
    let side = layout::CARD;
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
    let target = target(item);
    let artwork = item_art(cx, item, layout::CARD, card_radius(&target));
    framed(cx, artwork, title, subtitle, target)
}
