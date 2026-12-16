//! Downloads: the download manager's list with progress.
use crate::app::{App, Ctx, Element, Message};
use crate::backend::{DownloadAction, DownloadItem, DownloadKey, DownloadState, Hold};
use crate::pages::{notice, padded, page_title};
use crate::route::Route;
use crate::ui::style;
use crate::ui::theme::{alpha, radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::{icon_button_tip, secondary};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::icons::{icon, Icon};
use iced::widget::{button, column, container, progress_bar, row, text, Column, Text};
use iced::{Alignment, Length};

pub fn format_size(cx: &Ctx<'_>, bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        cx.i18n
            .tf("size.gb", &[("n", &format!("{:.1}", mb / 1000.0))])
    } else {
        cx.i18n.tf("size.mb", &[("n", &format!("{mb:.0}"))])
    }
}

fn actions<'a>(cx: &Ctx<'a>, d: &DownloadItem) -> Element<'a> {
    let button = |(glyph, tip, action): (Icon, &'static str, DownloadAction)| {
        let message = Message::ChangeDownload(d.key, action);
        icon_button_tip(cx, glyph, 16.0, false, cx.t(tip), Some(message))
    };
    let cancel = (Icon::X, "downloads.cancel", DownloadAction::Cancel);
    let remove = (Icon::Trash2, "downloads.remove", DownloadAction::Remove);
    let retry = (Icon::RefreshCw, "downloads.retry", DownloadAction::Resume);
    let pair = match d.state {
        DownloadState::Queued | DownloadState::Downloading => {
            let pause = (Icon::Pause, "downloads.pause", DownloadAction::Pause);
            [Some(pause), Some(cancel)]
        }
        DownloadState::Paused => {
            let resume = (Icon::Play, "downloads.resume", DownloadAction::Resume);
            [Some(resume), Some(cancel)]
        }
        DownloadState::Failed(_) if d.tracks_done == 0 => [Some(retry), Some(cancel)],
        DownloadState::Failed(_) | DownloadState::Partial => [Some(retry), Some(remove)],
        DownloadState::Done => {
            let sync = (Icon::RefreshCw, "downloads.sync", DownloadAction::Sync);
            let playlist = matches!(d.key, DownloadKey::Playlist(_));
            [playlist.then_some(sync), Some(remove)]
        }
    };
    row(pair.into_iter().flatten().map(button))
        .spacing(space::XS)
        .into()
}

fn item<'a>(cx: &Ctx<'a>, d: &'a DownloadItem, held: bool) -> Element<'a> {
    let pal = cx.pal;
    let progress = format!("{} %", (d.progress * 100.0).round() as u32);
    let tracks = cx.i18n.tf(
        "downloads.tracks",
        &[
            ("done", &d.tracks_done.to_string()),
            ("total", &d.tracks_total.to_string()),
        ],
    );
    let so_far = |label: &str| format!("{label} • {tracks}");
    let (status, color, glyph): (String, _, _) = match &d.state {
        DownloadState::Queued => (so_far(cx.t("downloads.queued")), pal.muted, Icon::Clock3),
        // The notice above the list says why.
        DownloadState::Downloading if held => {
            (so_far(cx.t("downloads.queued")), pal.muted, Icon::Clock3)
        }
        DownloadState::Downloading => (
            format!("{tracks} • {progress}"),
            pal.accent_text,
            Icon::Download,
        ),
        DownloadState::Paused => (
            so_far(cx.t("downloads.paused")),
            pal.muted,
            Icon::CirclePause,
        ),
        DownloadState::Done => (
            format!(
                "{} • {}",
                cx.t("downloads.done"),
                format_size(cx, d.size_bytes)
            ),
            pal.success,
            Icon::CircleCheck,
        ),
        DownloadState::Partial => (
            so_far(cx.t("downloads.partial")),
            pal.muted,
            Icon::CircleAlert,
        ),
        DownloadState::Failed(e) => (
            cx.i18n.tf("downloads.failed", &[("error", e)]),
            pal.danger,
            Icon::CircleAlert,
        ),
    };
    let unfinished = d.state.is_active() || d.state == DownloadState::Paused;
    let bar = unfinished.then(|| {
        let color = if d.state == DownloadState::Downloading && !held {
            pal.accent
        } else {
            pal.muted
        };
        progress_bar(0.0..=1.0, d.progress)
            .girth(4)
            .style(style::progress(pal, color))
    });
    let name = |label: &'a str| text(label).size(size::LEAD).font(SEMIBOLD);
    let title: Element<'a> = match d.key {
        DownloadKey::Track(_) => name(&d.title).into(),
        DownloadKey::Album(id) => title_link(cx, name(&d.title), Route::Album(id)),
        DownloadKey::Playlist(id) => title_link(cx, name(&d.title), Route::Playlist(id)),
    };
    container(
        row![
            art(cx, &d.picture, 56.0, radius::S),
            column![
                row![
                    title,
                    text(d.subtitle.as_str()).size(size::BODY).color(pal.muted),
                ]
                .spacing(space::S)
                .align_y(Alignment::Center),
                row![
                    icon(glyph, 14.0).color(color),
                    text(status).size(size::SMALL + 0.5).color(color)
                ]
                .spacing(space::S)
                .align_y(Alignment::Center),
                bar,
            ]
            .spacing(space::S)
            .width(Length::Fill),
            actions(cx, d),
        ]
        .spacing(space::L)
        .align_y(Alignment::Center),
    )
    .padding(space::M)
    .style(style::card_box(pal))
    .into()
}

fn title_link<'a>(cx: &Ctx<'a>, label: Text<'a>, route: Route) -> Element<'a> {
    button(label)
        .padding(0)
        .style(style::link(cx.pal, cx.pal.text))
        .on_press(Message::Navigate(route))
        .into()
}

/// Why nothing downloads, when something is left to download.
fn hold_notice<'a>(cx: &Ctx<'a>, hold: Hold) -> Element<'a> {
    let (glyph, label) = match hold {
        Hold::User => (Icon::CirclePause, cx.t("downloads.held_paused")),
        Hold::Offline => (Icon::WifiOff, cx.t("downloads.held_offline")),
        Hold::Metered => (Icon::Gauge, cx.t("downloads.held_metered")),
    };
    container(
        row![
            icon(glyph, 16.0).color(cx.pal.accent),
            text(label).size(size::BODY),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::M, space::L])
    .style(style::filled(alpha(cx.pal.accent, 0.12), radius::M))
    .into()
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let downloads = &app.downloads;
    let active = downloads.active();
    let summary = cx.i18n.tf(
        "downloads.summary",
        &[
            ("active", &active.to_string()),
            ("size", &format_size(cx, downloads.used_bytes)),
        ],
    );
    let body: Element<'a> = if downloads.items.is_empty() {
        notice(
            cx,
            Icon::Download,
            cx.t("downloads.empty_title"),
            cx.t("downloads.empty").to_owned(),
        )
    } else {
        let held = downloads.hold.is_some();
        let items = downloads.items.iter().map(|d| item(cx, d, held));
        Column::with_children(items).spacing(space::S).into()
    };
    let paused = downloads.hold == Some(Hold::User);
    let all = if paused {
        Some((Icon::Play, "downloads.resume_all"))
    } else {
        (active > 0).then_some((Icon::Pause, "downloads.pause_all"))
    };
    let all = all.map(|(glyph, label)| {
        let message = Message::PauseDownloads(!paused);
        secondary(cx.pal, Some(glyph), cx.t(label), Some(message))
    });
    let hold = downloads.hold.filter(|_| active > 0);
    padded(
        column![
            row![
                column![
                    page_title(cx.t("nav.downloads")),
                    text(summary).size(size::BODY).color(cx.pal.muted),
                ]
                .spacing(space::XS)
                .width(Length::Fill),
                all,
            ]
            .align_y(Alignment::End),
            hold.map(|h| hold_notice(cx, h)),
            body
        ]
        .spacing(space::XL),
    )
}
