//! « Téléphone »: DeezRust controlled from a phone on the same network.
use super::sections::{s, stack};
use super::SettingsMsg;
use crate::app::remote::Status;
use crate::app::{App, Ctx, Element, Message, RemoteMsg};
use crate::i18n::I18n;
use crate::stats::unix_now;
use crate::ui::pairing::trouble;
use crate::ui::style;
use crate::ui::theme::{size, space, SEMIBOLD};
use crate::ui::widgets::buttons::{danger, primary, secondary};
use crate::ui::widgets::controls::{group, setting_row, toggle_row};
use crate::ui::widgets::ellipsize;
use crate::ui::widgets::icons::{icon, Icon};
use dz_core::settings::Remote;
use dz_remote::Device;
use iced::widget::{column, container, row, text, text_input};
use iced::{Alignment, Length};

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let on = app.remote.status == Status::On;
    let mut groups = vec![group(cx, cx.t("remote.title"), main(app, cx))];
    if on {
        groups.push(group(cx, cx.t("settings.phone.devices"), devices(app, cx)));
    }
    groups.push(group(cx, cx.t("settings.phone.help"), help(cx)));
    stack(groups)
}

fn main<'a>(app: &'a App, cx: &Ctx<'a>) -> Vec<Element<'a>> {
    let mut rows = vec![toggle_row(
        cx,
        cx.t("settings.phone.enabled"),
        Some(cx.t("settings.phone.enabled_desc")),
        app.settings.remote.enabled,
        Some(|v| s(SettingsMsg::RemoteEnabled(v))),
    )];
    match &app.remote.status {
        Status::Off => {}
        Status::Starting => rows.push(
            container(
                text(cx.t("remote.starting"))
                    .size(size::BODY)
                    .color(cx.pal.muted),
            )
            .padding([space::M, 0.0])
            .into(),
        ),
        Status::Failed(problem) => rows.push(
            container(trouble(cx, problem, true))
                .padding([space::M, 0.0])
                .into(),
        ),
        Status::On => rows.push(setting_row(
            cx,
            cx.t("settings.phone.pair"),
            Some(cx.t("settings.phone.pair_desc")),
            primary(
                cx.pal,
                Some(Icon::QrCode),
                cx.t("settings.phone.pair_button"),
                Some(Message::Remote(RemoteMsg::Open)),
            ),
        )),
    }
    rows.push(port(app, cx));
    rows
}

fn devices<'a>(app: &'a App, cx: &Ctx<'a>) -> Vec<Element<'a>> {
    if app.remote.devices.is_empty() {
        let none = text(cx.t("settings.phone.none"))
            .size(size::BODY)
            .color(cx.pal.muted);
        return vec![container(none).padding([space::M, 0.0]).into()];
    }
    let now = unix_now().max(0) as u64;
    let phones = app.remote.devices.iter();
    phones.map(|d| device(cx, d, now)).collect()
}

fn device<'a>(cx: &Ctx<'a>, device: &'a Device, now: u64) -> Element<'a> {
    let pal = cx.pal;
    let (state, color) = if device.connected {
        (cx.t("settings.phone.connected").to_owned(), pal.success)
    } else {
        (seen(cx.i18n, device.last_seen, now), pal.muted)
    };
    row![
        icon(Icon::Smartphone, 20.0).color(if device.connected {
            pal.accent
        } else {
            pal.muted
        }),
        column![
            text(ellipsize(&device.name, 48))
                .size(size::BODY + 0.5)
                .font(SEMIBOLD),
            text(state).size(size::SMALL + 0.5).color(color),
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
        danger(
            pal,
            Some(Icon::Trash2),
            cx.t("settings.phone.remove"),
            Some(Message::Remote(RemoteMsg::Remove(device.id.clone()))),
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center)
    .padding([space::M, 0.0])
    .into()
}

/// "Vu il y a 5 min".
fn seen(i18n: I18n, last: u64, now: u64) -> String {
    let minutes = now.saturating_sub(last) / 60;
    let ago = |n: u64, key| i18n.tf(key, &[("n", &n.to_string())]);
    match minutes {
        0 => i18n.t("settings.phone.seen_now").to_owned(),
        1..=59 => ago(minutes, "settings.phone.seen_minutes"),
        60..=1_439 => ago(minutes / 60, "settings.phone.seen_hours"),
        1_440..=2_879 => i18n.t("settings.phone.seen_days_one").to_owned(),
        _ => ago(minutes / 1_440, "settings.phone.seen_days"),
    }
}

fn port<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let now = app.settings.remote.port;
    let typed = app.remote.typed_port();
    let submit = typed
        .filter(|port| *port != now)
        .map(|_| Message::Remote(RemoteMsg::SubmitPort));
    let field = text_input("", &app.remote.port_input)
        .on_input(|text| Message::Remote(RemoteMsg::PortInput(text)))
        .on_submit_maybe(submit.clone())
        .padding([space::S, space::M])
        .size(size::BODY)
        .width(84)
        .style(style::field(pal));
    let original = (now != Remote::DEFAULT_PORT && submit.is_none()).then(|| {
        secondary(
            pal,
            None,
            cx.t("settings.phone.default_port"),
            Some(s(SettingsMsg::RemotePort(Remote::DEFAULT_PORT))),
        )
    });
    let apply = submit
        .is_some()
        .then(|| secondary(pal, None, cx.t("settings.phone.port_button"), submit));
    let control = row![original, field, apply]
        .spacing(space::S)
        .align_y(Alignment::Center);
    let setting = setting_row(
        cx,
        cx.t("settings.phone.port"),
        Some(cx.t("settings.phone.port_desc")),
        control,
    );
    let wrong = typed.is_none().then(|| {
        let (min, max) = (Remote::PORTS.start(), Remote::PORTS.end());
        let range = [("min", &*min.to_string()), ("max", &*max.to_string())];
        text(cx.i18n.tf("settings.phone.port_wrong", &range))
            .size(size::SMALL + 0.5)
            .color(pal.danger)
    });
    column![setting, wrong]
        .padding(iced::Padding::default().bottom(if typed.is_none() { space::M } else { 0.0 }))
        .into()
}

fn help<'a>(cx: &Ctx<'a>) -> Vec<Element<'a>> {
    let pal = cx.pal;
    let item = |glyph, title: &'static str, words: &[&'static str]| -> Element<'a> {
        let words = words
            .iter()
            .map(|key| text(cx.t(key)).size(size::SMALL + 0.5).color(pal.muted));
        let title = text(cx.t(title)).size(size::BODY + 0.5).font(SEMIBOLD);
        row![
            icon(glyph, 20.0).color(pal.muted),
            column![title]
                .extend(words.map(Element::from))
                .spacing(space::XS)
                .width(Length::Fill),
        ]
        .spacing(space::L)
        .padding([space::M, 0.0])
        .into()
    };
    vec![
        item(
            Icon::Wifi,
            "settings.phone.wifi",
            &["settings.phone.wifi_desc"],
        ),
        item(
            Icon::ShieldCheck,
            "settings.phone.firewall",
            &[
                "settings.phone.firewall_desc",
                "settings.phone.firewall_fix",
            ],
        ),
        item(
            Icon::TriangleAlert,
            "settings.phone.public",
            &["settings.phone.public_desc"],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    #[test]
    fn last_seen_reads_as_people_say_it() {
        let seen = |ago: u64| seen(I18n::new(Lang::En), 1_000_000 - ago, 1_000_000);
        assert_eq!(seen(20), "Seen just now");
        assert_eq!(seen(5 * 60 + 10), "Seen 5 min ago");
        assert_eq!(seen(3 * 3_600), "Seen 3 h ago");
        assert_eq!(seen(30 * 3_600), "Seen yesterday");
        assert_eq!(seen(4 * 86_400), "Seen 4 days ago");
        // A clock put back.
        assert_eq!(super::seen(I18n::new(Lang::Fr), 50, 10), "Vu à l'instant");
    }
}
