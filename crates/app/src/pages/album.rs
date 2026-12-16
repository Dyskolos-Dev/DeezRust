//! Album page.
use crate::app::{App, Collection, Ctx, Element, Message, TrackSource};
use crate::backend::{DownloadAction, DownloadKey, DownloadState};
use crate::route::Route;
use crate::ui::dialog::PlaylistMsg;
use crate::ui::style;
use crate::ui::theme::{size, space};
use crate::ui::widgets::buttons::{artist_links, fab, icon_button_tip, with_tip};
use crate::ui::widgets::context_menu::{self, dropdown};
use crate::ui::widgets::header::{header, meta_line, Header};
use crate::ui::widgets::icons::{icon, solid, Icon, Solid};
use crate::ui::widgets::track_row::track_list;
use dz_core::Album;
use iced::widget::{button, column, container, row, text};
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

/// ♥ for an album, an artist or a playlist: keep it in the library.
fn save_button<'a>(cx: &Ctx<'a>, collection: Collection, saved: bool) -> Element<'a> {
    let message = Message::ToggleSaved(collection);
    if !saved {
        let tip = cx.t("menu.save");
        return icon_button_tip(cx, Icon::Heart, 24.0, false, tip, Some(message));
    }
    let filled = container(solid(Solid::Heart, 24.0, cx.pal.accent)).center(40);
    let saved = button(filled)
        .padding(0)
        .style(style::icon(cx.pal, true))
        .on_press(message);
    with_tip(cx, saved, cx.t("menu.unsave"))
}

fn download_key(collection: &Collection) -> Option<DownloadKey> {
    match collection {
        Collection::Album(id) => Some(DownloadKey::Album(*id)),
        Collection::Playlist(id) => Some(DownloadKey::Playlist(*id)),
        Collection::Artist(_) | Collection::Mix(_) => None,
    }
}

/// Downloads an album or a playlist, or says where its download is and moves it on.
fn download_button<'a>(cx: &Ctx<'a>, collection: Collection, key: DownloadKey) -> Element<'a> {
    let change = |action| Message::ChangeDownload(key, action);
    let (glyph, on, tip, message) = match cx.downloads.get(key).map(|d| &d.state) {
        None => {
            let download = Message::DownloadCollection(collection);
            (Icon::Download, false, cx.t("menu.download"), download)
        }
        Some(DownloadState::Queued | DownloadState::Downloading) => {
            let tip = cx.t("downloads.in_progress");
            let follow = Message::Navigate(Route::Downloads);
            (Icon::LoaderCircle, true, tip, follow)
        }
        Some(DownloadState::Paused) => {
            let tip = cx.t("downloads.resume");
            (Icon::CirclePlay, true, tip, change(DownloadAction::Resume))
        }
        Some(DownloadState::Partial | DownloadState::Failed(_)) => {
            let tip = cx.t("downloads.retry");
            (Icon::RefreshCw, true, tip, change(DownloadAction::Resume))
        }
        Some(DownloadState::Done) if matches!(key, DownloadKey::Playlist(_)) => {
            let tip = cx.t("downloads.sync_tip");
            (
                Icon::CircleArrowDown,
                true,
                tip,
                change(DownloadAction::Sync),
            )
        }
        Some(DownloadState::Done) => {
            let shown = Message::Navigate(Route::Downloaded);
            (Icon::CircleArrowDown, true, cx.t("downloads.done"), shown)
        }
    };
    icon_button_tip(cx, glyph, 22.0, on, tip, Some(message))
}

/// The entry of the ⋯ menu that undoes a download.
fn undo_download(cx: &Ctx<'_>, key: DownloadKey) -> Option<(Icon, &'static str, Message)> {
    let download = cx.downloads.get(key)?;
    Some(if download.state.is_active() {
        let cancel = Message::ChangeDownload(key, DownloadAction::Cancel);
        (Icon::X, cx.t("menu.cancel_download"), cancel)
    } else {
        let remove = Message::ChangeDownload(key, DownloadAction::Remove);
        (Icon::Trash2, cx.t("menu.remove_download"), remove)
    })
}

/// What the header of an album, artist or playlist page offers.
pub struct Actions {
    pub collection: Collection,
    /// The tracks of the page.
    pub tracks: TrackSource,
    /// In the library; `None` when that is not up to the user (their own playlists).
    pub saved: Option<bool>,
    pub link: String,
    /// More entries for the ⋯ menu.
    pub more: Vec<(Icon, &'static str, Message)>,
}

/// Play, shuffle, ♥, download and a ⋯ menu.
pub fn actions<'a>(cx: &Ctx<'a>, actions: Actions) -> Element<'a> {
    let c = *cx;
    let Actions {
        collection,
        tracks,
        saved,
        link,
        mut more,
    } = actions;
    let download = download_key(&collection);
    more.extend(download.and_then(|key| undo_download(cx, key)));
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
            Some(Message::PlayCollection(collection.clone(), true)),
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);
    if let Some(saved) = saved {
        r = r.push(save_button(cx, collection.clone(), saved));
    }
    if let Some(key) = download {
        r = r.push(download_button(cx, collection, key));
    }
    r.push(dropdown(
        container(icon(Icon::Ellipsis, 24.0).color(cx.pal.muted)).center(40),
        move || {
            let mut items = vec![
                context_menu::item(
                    &c,
                    Icon::ListEnd,
                    c.t("menu.add_to_queue"),
                    Message::EnqueueAll(tracks.clone()),
                ),
                context_menu::item(
                    &c,
                    Icon::ListPlus,
                    c.t("menu.add_to_playlist"),
                    Message::Playlist(PlaylistMsg::PickAll(tracks.clone())),
                ),
            ];
            items.extend(
                more.iter()
                    .map(|(glyph, label, on)| context_menu::item(&c, *glyph, *label, on.clone())),
            );
            items.push(context_menu::item(
                &c,
                Icon::Link,
                c.t("menu.copy_link"),
                Message::CopyLink(link.clone()),
            ));
            context_menu::panel(&c, None, items, 250.0)
        },
    ))
    .into()
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>, album: &'a Album) -> Element<'a> {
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
                    Actions {
                        collection: Collection::Album(album.id),
                        tracks: TrackSource::Album(album.id),
                        saved: Some(app.is_saved(&Collection::Album(album.id))),
                        link: format!("https://www.deezer.com/album/{}", album.id),
                        more: Vec::new(),
                    },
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
