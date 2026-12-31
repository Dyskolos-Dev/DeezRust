//! "À propos", under every section: the logo, the version and where the updates are, the
//! project's links, what DeezRust is not, and who made it.
use super::sections::update_status;
use crate::app::{App, Ctx, Element, Message};
use crate::ui::brand;
use crate::ui::style;
use crate::ui::theme::{size, space, SEMIBOLD};
use crate::ui::widgets::buttons::link;
use iced::widget::{column, row, rule, text};
use iced::{Alignment, Length};

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let small = size::SMALL + 0.5;
    let dot = || text("·").size(small).color(pal.faint);
    let version = cx
        .i18n
        .tf("about.version", &[("version", env!("CARGO_PKG_VERSION"))]);
    let mut version_line = row![text(version).size(small).color(pal.muted)]
        .spacing(space::S)
        .align_y(Alignment::Center);
    let (status, color) = update_status(app, cx);
    if !status.is_empty() {
        version_line = version_line
            .push(dot())
            .push(text(status).size(small).color(color));
    }
    let open = |url: &str| Message::OpenUrl(url.to_owned());
    let links = row![
        link(pal, "GitHub", small, pal.accent_text, open(brand::REPO_URL)),
        dot(),
        link(
            pal,
            cx.t("about.report"),
            small,
            pal.accent_text,
            open(brand::ISSUES_URL)
        ),
        dot(),
        link(
            pal,
            cx.t("about.licences"),
            small,
            pal.accent_text,
            Message::ShowLicences,
        ),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    let identity = row![brand::logo(36.0), brand::wordmark(pal, size::H2)]
        .spacing(10)
        .align_y(Alignment::Center);
    column![
        rule::horizontal(1).style(style::divider(pal)),
        column![
            text(cx.t("about.title"))
                .size(size::TINY + 0.5)
                .font(SEMIBOLD)
                .color(pal.faint),
            identity,
            version_line,
            links,
            text(cx.t("login.disclaimer"))
                .size(size::TINY + 0.5)
                .color(pal.faint),
            brand::credits(pal),
        ]
        .spacing(space::S + 2.0)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .padding([space::XL, 0.0]),
    ]
    .into()
}
