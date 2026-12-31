//! The dialog that pairs a phone: a QR code to scan, or, before that, turning the remote on. The
//! party has its own code there, never at the same time as this one: see [`party`].
pub mod party;

use crate::app::remote::party::View;
use crate::app::remote::{Invitation, Invite, Problem, Status};
use crate::app::{App, Ctx, Element, Message, RemoteMsg};
use crate::pages::settings::SettingsMsg;
use crate::ui::style;
use crate::ui::theme::{alpha, radius, size, space, Pal, SEMIBOLD};
use crate::ui::widgets::buttons::{icon_button_tip, link, primary, secondary};
use crate::ui::widgets::format_time;
use crate::ui::widgets::icons::{icon, Icon};
use dz_remote::Address;
use iced::widget::{column, container, pick_list, qr_code, row, text};
use iced::{border, Alignment, Border, Color, Length};
use std::fmt;

const WIDTH: f32 = 460.0;
/// With the code on the left, what to do on the right: a small window has more width than height.
const WIDTH_CODE: f32 = 700.0;
/// The side of the light plate the code is on.
const PLATE: f32 = 300.0;
/// Around the code, on top of what the widget leaves: four modules in all, as the norm wants.
const QUIET: f32 = 14.0;

/// How wide the dialog is.
pub fn width(app: &App) -> f32 {
    let hosting = &app.remote.hosting;
    if hosting.view != View::Pair {
        let shown = hosting.poster.as_ref().is_some_and(|p| p.url.is_some());
        return if shown { WIDTH_CODE } else { WIDTH };
    }
    match &app.remote.invite {
        Some(Invite {
            invitation: Ok(_),
            paired: None,
            ..
        }) => WIDTH_CODE,
        _ => WIDTH,
    }
}

pub fn title<'a>(app: &App, cx: &Ctx<'a>) -> &'a str {
    let party = app.remote.status == Status::On && app.remote.hosting.view != View::Pair;
    cx.t(if party { "party.title" } else { "remote.title" })
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let hosting = &app.remote.hosting;
    if app.remote.status == Status::On && hosting.view != View::Pair {
        return party::view(cx, hosting);
    }
    let party = hosting.party.is_some();
    match (&app.remote.status, &app.remote.invite) {
        (Status::Off, _) => offer(cx),
        (Status::Failed(problem), _) => {
            let to_settings = help(cx, cx.t("remote.settings"));
            column![trouble(cx, problem, true), to_settings]
                .spacing(space::L)
                .into()
        }
        (Status::On, Some(invite)) => match (&invite.paired, &invite.invitation) {
            (Some((name, _)), _) => paired(cx, name),
            // Tried again by itself.
            (None, Err(problem)) => trouble(cx, problem, false),
            (None, Ok(invitation)) => {
                let code = scan(cx, invite, invitation);
                if party {
                    column![party::not_for_guests(cx), code]
                } else {
                    column![code, party::invitation(cx)]
                }
                .spacing(space::L)
                .into()
            }
        },
        (Status::Starting, _) | (Status::On, None) => note(cx, cx.t("remote.starting")),
    }
}

fn note<'a>(cx: &Ctx<'a>, words: &'a str) -> Element<'a> {
    text(words).size(size::BODY).color(cx.pal.muted).into()
}

/// The help is in the settings.
fn help<'a>(cx: &Ctx<'a>, label: &'a str) -> Element<'a> {
    let pal = cx.pal;
    link(
        pal,
        label,
        size::SMALL + 0.5,
        pal.accent_text,
        Message::Remote(RemoteMsg::Settings),
    )
    .into()
}

/// The remote is off: what it is, and a button that turns it on.
fn offer<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let on = Message::Settings(SettingsMsg::RemoteEnabled(true));
    let pal = cx.pal;
    let picture = container(icon(Icon::Smartphone, 34.0).color(pal.accent))
        .center(72)
        .style(style::filled(alpha(pal.accent, 0.14), radius::L));
    let what = row![
        picture,
        text(cx.t("remote.offer"))
            .size(size::BODY + 0.5)
            .width(Length::Fill)
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);
    let warning = row![
        icon(Icon::ShieldCheck, 18.0).color(pal.muted),
        text(cx.t("remote.offer_network"))
            .size(size::SMALL + 0.5)
            .color(pal.muted)
            .width(Length::Fill),
    ]
    .spacing(space::M);
    column![
        what,
        container(warning).padding(space::M).style(sunken(pal)),
        row![
            container(help(cx, cx.t("remote.more"))).width(Length::Fill),
            primary(
                cx.pal,
                Some(Icon::Smartphone),
                cx.t("remote.turn_on"),
                Some(on)
            ),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(space::L)
    .into()
}

/// What is wrong and what to do; `retry`: with a button to try again.
pub fn trouble<'a>(cx: &Ctx<'a>, problem: &Problem, retry: bool) -> Element<'a> {
    let (what, todo) = problem.texts(cx.i18n);
    let words = column![text(what).size(size::BODY).font(SEMIBOLD), note(cx, todo),]
        .spacing(space::XS)
        .width(Length::Fill);
    let again = retry.then(|| {
        secondary(
            cx.pal,
            Some(Icon::RefreshCw),
            cx.t("action.retry"),
            Some(Message::Remote(RemoteMsg::Retry(true))),
        )
    });
    row![
        icon(Icon::TriangleAlert, 20.0).color(cx.pal.danger),
        words,
        again
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .into()
}

fn paired<'a>(cx: &Ctx<'a>, name: &str) -> Element<'a> {
    let pal = cx.pal;
    let title = cx.i18n.tf("remote.paired", &[("name", name)]);
    container(
        column![
            icon(Icon::CircleCheck, 56.0).color(pal.success),
            text(title).size(size::H3).font(SEMIBOLD),
            note(cx, cx.t("remote.paired_desc")),
        ]
        .spacing(space::M)
        .align_x(Alignment::Center),
    )
    .center_x(Length::Fill)
    .padding([space::L, 0.0])
    .into()
}

/// An address in the list to choose from.
#[derive(Debug, Clone, PartialEq)]
struct Place(Address);

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Address { ip, interface } = &self.0;
        write!(f, "{interface} · {ip}")
    }
}

/// The networks of this computer, to choose the one the code leads to.
fn places<'a>(cx: &Ctx<'a>, addresses: &[Address], chosen: Option<&Address>) -> Element<'a> {
    let pal = cx.pal;
    let places: Vec<Place> = addresses.iter().cloned().map(Place).collect();
    let pick = pick_list(places, chosen.cloned().map(Place), |Place(address)| {
        Message::Remote(RemoteMsg::PickAddress(address))
    })
    .width(Length::Fill)
    .text_size(size::BODY)
    .padding([space::S, space::M])
    .style(style::pick(pal))
    .menu_style(style::pick_menu(pal));
    let label = text(cx.t("remote.address"))
        .size(size::SMALL + 0.5)
        .color(pal.muted);
    column![label, pick].spacing(space::XS).into()
}

/// A box in the dialog, told from it in every theme.
fn sunken(pal: Pal) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(pal.card.into()),
        border: Border {
            color: pal.border,
            width: 1.0,
            radius: radius::M.into(),
        },
        ..container::Style::default()
    }
}

/// Dark on light in every theme: many phones do not read it the other way round.
fn plate<'a>(pal: Pal, invitation: &'a Invitation) -> Element<'a> {
    let code = invitation.code.as_ref().map(|data| {
        qr_code(data)
            .total_size(PLATE - 2.0 * QUIET)
            .style(|_| qr_code::Style {
                cell: Color::BLACK,
                background: Color::WHITE,
            })
    });
    container(code.map(Element::from))
        .center(PLATE)
        .style(move |_| container::Style {
            background: Some(Color::WHITE.into()),
            // The dialog may be white too.
            border: border::rounded(radius::L).width(1).color(pal.border),
            ..container::Style::default()
        })
        .into()
}

fn scan<'a>(cx: &Ctx<'a>, invite: &'a Invite, invitation: &'a Invitation) -> Element<'a> {
    let pal = cx.pal;
    let left = invitation
        .expires_at
        .saturating_duration_since(invite.now)
        .as_secs();
    let renewed = cx
        .i18n
        .tf("remote.renewed_in", &[("time", &format_time(left * 1000))]);
    let mut words = column![
        text(cx.t("remote.scan")).size(size::LEAD).font(SEMIBOLD),
        row![
            icon(Icon::Clock, 14.0).color(pal.muted),
            text(renewed).size(size::SMALL + 0.5).color(pal.muted),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center),
    ]
    .spacing(space::S);
    let label = |key| text(cx.t(key)).size(size::SMALL + 0.5).color(pal.muted);
    if invite.addresses.len() > 1 {
        let places = places(cx, &invite.addresses, invite.address.as_ref());
        words = words.push(container(places).padding(iced::Padding::default().top(space::S)));
    }
    let url = row![
        text(invitation.url.as_str())
            .size(size::SMALL + 0.5)
            .wrapping(text::Wrapping::Glyph)
            .width(Length::Fill),
        icon_button_tip(
            cx,
            Icon::Copy,
            14.0,
            false,
            cx.t("remote.copy"),
            Some(Message::CopyLink(invitation.url.clone())),
        ),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    let url = container(url)
        .padding([space::XS, space::M])
        .style(sunken(pal));
    words = words
        .push(
            column![label("remote.type_it"), url]
                .spacing(space::XS)
                .padding(iced::Padding::default().top(space::S)),
        )
        .push(help(cx, cx.t("remote.trouble")));
    row![plate(pal, invitation), words.width(Length::Fill)]
        .spacing(space::XL)
        .align_y(Alignment::Center)
        .into()
}
