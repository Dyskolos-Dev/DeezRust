//! Artist page: top tracks, discography, related artists, biography.
use crate::app::{App, Collection, Ctx, Element, Message, TrackSource};
use crate::pages::album::{actions, Actions};
use crate::pages::inset;
use crate::route::Route;
use crate::ui::theme::{size, space, BOLD};
use crate::ui::widgets::carousel::section;
use crate::ui::widgets::cover::{card, CardTarget};
use crate::ui::widgets::format_count;
use crate::ui::widgets::header::{header, meta_line, Header};
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::track_row::{track_row, RowOptions};
use dz_core::Artist;
use dz_deezer::MixKind;
use iced::widget::{column, container, text, Column};

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>, artist: &'a Artist) -> Element<'a> {
    let mut parts = Vec::new();
    if let Some(fans) = artist.fans {
        parts.push(cx.i18n.tf("artist.fans", &[("n", &format_count(fans))]));
    }
    parts.push(
        cx.i18n
            .count(artist.albums.len(), "count.releases_one", "count.releases"),
    );
    let artist_mix = Collection::Mix(MixKind::Artist(artist.id).id());
    let actions = actions(
        cx,
        Actions {
            collection: Collection::Artist(artist.id),
            tracks: TrackSource::ArtistTop(artist.id),
            saved: Some(app.is_saved(&Collection::Artist(artist.id))),
            download: false,
            link: format!("https://www.deezer.com/artist/{}", artist.id),
            more: vec![(
                Icon::Radio,
                cx.t("menu.artist_mix"),
                Message::PlayCollection(artist_mix, false),
            )],
        },
    );

    let top = Column::with_children(artist.top_tracks.iter().take(5).enumerate().map(|(i, t)| {
        track_row(
            cx,
            t,
            TrackSource::ArtistTop(artist.id),
            i,
            RowOptions {
                number: i + 1,
                show_album: true,
                show_cover: true,
            },
        )
    }))
    .spacing(space::XXS);

    let albums = artist
        .albums
        .iter()
        .map(|a| {
            let year = a
                .release_date
                .as_deref()
                .and_then(|d| d.get(..4))
                .unwrap_or("");
            let kind = crate::pages::album::kind_label(cx, a.record_type.as_deref());
            card(
                cx,
                &a.cover,
                a.title.clone(),
                format!("{year} • {kind}"),
                CardTarget {
                    open: Some(Message::Navigate(Route::Album(a.id))),
                    play: Some(Message::PlayCollection(Collection::Album(a.id), false)),
                    round: false,
                },
            )
        })
        .collect();
    let related = artist
        .related
        .iter()
        .map(|a| {
            card(
                cx,
                &a.picture,
                a.name.clone(),
                cx.t("kind.artist").to_owned(),
                CardTarget {
                    open: Some(Message::Navigate(Route::Artist(a.id))),
                    play: Some(Message::PlayCollection(Collection::Artist(a.id), false)),
                    round: true,
                },
            )
        })
        .collect();

    let mut body = column![
        column![
            inset(text(cx.t("artist.popular")).size(size::H2).font(BOLD)),
            top
        ]
        .spacing(space::M),
        section(
            cx,
            cx.t("artist.discography").to_owned(),
            None,
            albums,
            None
        ),
        section(cx, cx.t("artist.related").to_owned(), None, related, None),
    ]
    .spacing(space::XXL);
    if let Some(bio) = &artist.bio {
        body = body.push(inset(
            column![
                text(cx.t("artist.about")).size(size::H2).font(BOLD),
                text(bio.as_str()).size(size::LEAD).color(cx.pal.muted),
            ]
            .spacing(space::M),
        ));
    }
    column![
        header(
            cx,
            Header {
                picture: &artist.picture,
                round: true,
                kind: cx.t("kind.artist").to_owned(),
                title: artist.name.clone(),
                meta: meta_line(cx, None, parts),
                actions,
            },
        ),
        container(body).padding([space::S, space::XL]),
    ]
    .spacing(space::S)
    .into()
}
