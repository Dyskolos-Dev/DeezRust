//! Downloads: the download manager's list with progress.
use crate::app::{App, Ctx, Element, Message};
use crate::backend::{DownloadItem, DownloadState};
use crate::pages::{notice, padded, page_title};
use crate::ui::style;
use crate::ui::theme::{radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::icon_button_tip;
use crate::ui::widgets::cover::art;
use crate::ui::widgets::icons::{icon, Icon};
use iced::widget::{column, container, progress_bar, row, text, Column};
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

fn item<'a>(cx: &Ctx<'a>, d: &'a DownloadItem) -> Element<'a> {
    let pal = cx.pal;
    let progress = format!("{} %", (d.progress * 100.0).round() as u32);
    let tracks = cx.i18n.tf(
        "downloads.tracks",
        &[
            ("done", &d.tracks_done.to_string()),
            ("total", &d.tracks_total.to_string()),
        ],
    );
    let (status, color, glyph): (String, _, _) = match &d.state {
        DownloadState::Queued => (cx.t("downloads.queued").to_owned(), pal.muted, Icon::Clock3),
        DownloadState::Downloading => {
            (format!("{tracks} • {progress}"), pal.accent, Icon::Download)
        }
        DownloadState::Done => (
            format!(
                "{} • {}",
                cx.t("downloads.done"),
                format_size(cx, d.size_bytes)
            ),
            pal.success,
            Icon::CircleCheck,
        ),
        DownloadState::Failed(e) => (
            cx.i18n.tf("downloads.failed", &[("error", e)]),
            pal.danger,
            Icon::CircleAlert,
        ),
    };
    let bar: Element<'a> = match d.state {
        DownloadState::Downloading | DownloadState::Queued => progress_bar(0.0..=1.0, d.progress)
            .girth(4)
            .style(style::progress(pal, pal.accent))
            .into(),
        _ => iced::widget::space().into(),
    };
    let action = match d.state {
        DownloadState::Done => icon_button_tip(
            cx,
            Icon::Trash2,
            16.0,
            false,
            cx.t("downloads.remove"),
            Some(Message::CancelDownload(d.id)),
        ),
        _ => icon_button_tip(
            cx,
            Icon::X,
            16.0,
            false,
            cx.t("downloads.cancel"),
            Some(Message::CancelDownload(d.id)),
        ),
    };
    container(
        row![
            art(cx, &d.picture, 56.0, radius::S),
            column![
                row![
                    text(d.title.as_str()).size(size::LEAD).font(SEMIBOLD),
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
            action,
        ]
        .spacing(space::L)
        .align_y(Alignment::Center),
    )
    .padding(space::M)
    .style(style::card_box(pal))
    .into()
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let active = app
        .downloads
        .iter()
        .filter(|d| matches!(d.state, DownloadState::Downloading | DownloadState::Queued))
        .count();
    let stored: u64 = app
        .downloads
        .iter()
        .filter(|d| d.state == DownloadState::Done)
        .map(|d| d.size_bytes)
        .sum();
    let summary = cx.i18n.tf(
        "downloads.summary",
        &[
            ("active", &active.to_string()),
            ("size", &format_size(cx, stored)),
        ],
    );
    let body: Element<'a> = if app.downloads.is_empty() {
        notice(
            cx,
            Icon::Download,
            cx.t("downloads.empty_title"),
            cx.t("downloads.empty").to_owned(),
        )
    } else {
        Column::with_children(app.downloads.iter().rev().map(|d| item(cx, d)))
            .spacing(space::S)
            .into()
    };
    padded(
        column![
            column![
                page_title(cx.t("nav.downloads")),
                text(summary).size(size::BODY).color(cx.pal.muted),
            ]
            .spacing(space::XS),
            body
        ]
        .spacing(space::XL),
    )
}
