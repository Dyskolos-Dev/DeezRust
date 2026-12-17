//! « Confidentialité »: the listening statistics, kept on this computer only.
use super::sections::{s, stack};
use super::SettingsMsg;
use crate::app::{App, Ctx, Element, Message};
use crate::route::Route;
use crate::stats::StatsMsg;
use crate::ui::widgets::buttons::{danger, secondary};
use crate::ui::widgets::controls::{group, setting_row, toggle_row};
use crate::ui::widgets::icons::Icon;
use iced::widget::row;

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let stats = |msg| Some(Message::Stats(msg));
    stack(vec![group(
        cx,
        cx.t("settings.privacy.stats"),
        vec![
            toggle_row(
                cx,
                cx.t("settings.privacy.record"),
                Some(cx.t("settings.privacy.record_desc")),
                app.settings.privacy.record_stats,
                Some(|v| s(SettingsMsg::RecordStats(v))),
            ),
            setting_row(
                cx,
                cx.t("settings.privacy.see"),
                None,
                secondary(
                    cx.pal,
                    Some(Icon::ChartColumn),
                    cx.t("nav.stats"),
                    Some(Message::Navigate(Route::Stats)),
                ),
            ),
            setting_row(
                cx,
                cx.t("settings.privacy.export"),
                Some(cx.t("settings.privacy.export_desc")),
                secondary(
                    cx.pal,
                    Some(Icon::FileDown),
                    cx.t("settings.privacy.export_button"),
                    stats(StatsMsg::Export),
                ),
            ),
            setting_row(
                cx,
                cx.t("settings.privacy.clear"),
                Some(cx.t("settings.privacy.clear_desc")),
                row![danger(
                    cx.pal,
                    Some(Icon::Trash2),
                    cx.t("settings.privacy.clear_button"),
                    stats(StatsMsg::AskClear),
                )],
            ),
        ],
    )])
}
