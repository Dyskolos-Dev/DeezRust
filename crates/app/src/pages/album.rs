//! Album page.
use crate::app::{App, Collection, Ctx, Element, Message, TrackSource};
use crate::backend::{DownloadTarget, PlayerCommand};
use crate::ui::theme::{size, space};
use crate::ui::widgets::buttons::{artist_links, fab, icon_button_tip};
use crate::ui::widgets::context_menu::{self, dropdown};
use crate::ui::widgets::header::{header, meta_line, Header};
use crate::ui::widgets::icons::{icon, Icon};
use crate::ui::widgets::track_row::track_list;
use dz_core::Album;
use iced::widget::{column, container, row, text};
use iced::Alignment;

pub fn kind_label(cx: &Ctx<'_>, record_type: Option<&str>) -> &'static str {
    match record_type {
        Some("single") => cx.t("kind.single"),
        Some("ep") => cx.t("kind.ep"),
        Some("compile") => cx.t("kind.compilation"),
        _ => cx.t("kind.album"),
    }
}

pub fn total_duration(cx: &Ctx<'_>, secs: u32) -> String {
    let minutes = secs / 60;
    if minutes >= 60 {
        cx.i18n.tf(
            "duration.hours",
            &[
                ("h", &(minutes / 60).to_string()),
                ("m", &(minutes % 60).to_string()),
            ],
        )
    } else {
        cx.i18n
            .tf("duration.minutes", &[("m", &minutes.to_string())])
    }
}

/// Play, shuffle, download and a ⋯ menu.
pub fn actions<'a>(
    cx: &Ctx<'a>,
    collection: Collection,
    download: Option<DownloadTarget>,
    queue: Vec<dz_core::Track>,
    link: String,
) -> Element<'a> {
    let c = *cx;
    let mut r = row![
        fab(
            cx.pal,
            false,
            56.0,
            Message::PlayCollection(collection.clone(), false)
        ),
        icon_button_tip(
            cx,
            Icon::Shuffle,
            24.0,
            false,
            cx.t("action.shuffle"),
            Some(Message::PlayCollection(collection, true)),
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);
    if let Some(target) = download {
        r = r.push(icon_button_tip(
            cx,
            Icon::Download,
            22.0,
            false,
            cx.t("menu.download"),
            Some(Message::Download(target)),
        ));
    }
    r.push(dropdown(
        container(icon(Icon::Ellipsis, 24.0).color(cx.pal.muted)).center(40),
        move || {
            context_menu::panel(
                &c,
                None,
                vec![
                    context_menu::item(
                        &c,
                        Icon::ListEnd,
                        c.t("menu.add_to_queue"),
                        Message::Player(PlayerCommand::Enqueue(queue.clone())),
                    ),
                    context_menu::item(
                        &c,
                        Icon::Link,
                        c.t("menu.copy_link"),
                        Message::CopyLink(link.clone()),
                    ),
                ],
                230.0,
            )
        },
    ))
    .into()
}

pub fn view<'a>(_app: &'a App, cx: &Ctx<'a>, album: &'a Album) -> Element<'a> {
    let duration: u32 = album.tracks.iter().map(|t| t.duration_secs).sum();
    let mut parts = Vec::new();
    if let Some(year) = album.release_date.as_deref().and_then(|d| d.get(..4)) {
        parts.push(year.to_owned());
    }
    parts.push(
        cx.i18n
            .count(album.tracks.len(), "count.tracks_one", "count.tracks"),
    );
    parts.push(total_duration(cx, duration));
    let meta = meta_line(
        cx,
        Some(artist_links(cx, &album.artists, size::BODY, cx.pal.text)),
        parts,
    );
    let mut footer = column![].spacing(space::XXS);
    if let Some(date) = &album.release_date {
        footer = footer.push(
            text(cx.i18n.tf("album.released", &[("date", date)]))
                .size(size::SMALL)
                .color(cx.pal.muted),
        );
    }
    if let Some(label) = &album.label {
        footer = footer.push(
            text(format!("℗ {label}"))
                .size(size::SMALL)
                .color(cx.pal.faint),
        );
    }
    column![
        header(
            cx,
            Header {
                picture: &album.cover,
                round: false,
                kind: kind_label(cx, album.record_type.as_deref()).to_owned(),
                title: album.title.clone(),
                meta,
                actions: actions(
                    cx,
                    Collection::Album(album.id),
                    Some(DownloadTarget::Album(album.clone())),
                    album.tracks.clone(),
                    format!("https://www.deezer.com/album/{}", album.id),
                ),
            },
        ),
        container(track_list(
            cx,
            &album.tracks,
            TrackSource::Album(album.id),
            false,
            false
        ))
        .padding([0.0, space::XL]),
        container(footer).padding([space::L, space::XXL]),
    ]
    .spacing(space::S)
    .into()
}
