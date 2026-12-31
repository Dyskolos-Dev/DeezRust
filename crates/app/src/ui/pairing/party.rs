//! The party in the dialog of the phones: what it is, the code of the guests in colours of its
//! own, who is there, and the code in the whole window.
use super::*;
use crate::app::remote::party::{Hosting, Poster, View};
use crate::ui::theme::{mix, BLACK, BOLD, ON_MEDIA};
use crate::ui::widgets::buttons::danger;
use crate::ui::widgets::ellipsize;
use dz_remote::Guest;
use iced::widget::{button, center_x, column, responsive, scrollable, space as gap};
use iced::{gradient, Background, Radians, Theme};

/// Those of the party, here and on the phones, whatever the theme: the code that pairs a phone
/// is never on them.
const COLOURS: [Color; 3] = [
    Color::from_rgb8(0x7C, 0x3A, 0xED),
    Color::from_rgb8(0xC0, 0x26, 0xD3),
    Color::from_rgb8(0xF0, 0x51, 0x2B),
];
/// About three guests: the others scroll.
const GUESTS: f32 = 148.0;
/// The side of the code on its card.
const CODE: f32 = 252.0;

pub fn show(view: View) -> Message {
    Message::Remote(RemoteMsg::Show(view))
}

fn festive(r: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let [from, through, to] = COLOURS;
        let gradient = gradient::Linear::new(Radians(2.45))
            .add_stop(0.0, from)
            .add_stop(0.55, through)
            .add_stop(1.0, to);
        container::Style {
            background: Some(Background::Gradient(gradient.into())),
            text_color: Some(ON_MEDIA),
            border: border::rounded(r),
            ..container::Style::default()
        }
    }
}

fn glyph<'a>(side: f32) -> Element<'a> {
    container(icon(Icon::PartyPopper, side * 0.48).color(ON_MEDIA))
        .center(side)
        .style(festive(side * 0.3))
        .into()
}

/// The code on its white plate, `side` large in all.
fn code<'a>(poster: &'a Poster, side: f32) -> Element<'a> {
    let data = poster.code.as_ref().map(|data| {
        // Four modules around the code, as the norm wants: the widget leaves two.
        let quiet = side * 0.045;
        qr_code(data)
            .total_size(side - 2.0 * quiet)
            .style(|_| qr_code::Style {
                cell: Color::BLACK,
                background: Color::WHITE,
            })
    });
    container(data.map(Element::from))
        .center(side)
        .style(style::filled(Color::WHITE, radius::L))
        .into()
}

/// A way to the party from the code that pairs a phone.
pub fn invitation<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let words = column![
        text(cx.t("party.title")).size(size::BODY).font(SEMIBOLD),
        text(cx.t("party.short"))
            .size(size::SMALL + 0.5)
            .color(pal.muted),
    ]
    .spacing(space::XXS)
    .width(Length::Fill);
    button(
        row![
            glyph(40.0),
            words,
            icon(Icon::ChevronRight, 18.0).color(pal.muted)
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(space::M)
    .style(style::choice_card(pal, false))
    .on_press(show(View::Party))
    .into()
}

/// During a party, over the code that pairs a phone: it is not for the guests.
pub fn not_for_guests<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    container(
        row![
            icon(Icon::ShieldAlert, 20.0).color(pal.danger),
            text(cx.t("party.own_warning"))
                .size(size::BODY)
                .width(Length::Fill),
            secondary(
                pal,
                Some(Icon::PartyPopper),
                cx.t("party.show"),
                Some(show(View::Party))
            ),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .padding(space::M)
    .style(sunken(pal))
    .into()
}

pub fn view<'a>(cx: &Ctx<'a>, hosting: &'a Hosting) -> Element<'a> {
    match (&hosting.party, &hosting.poster) {
        (Some(party), Some(poster)) => on(cx, hosting, poster, &party.guests),
        (Some(_), None) => note(cx, cx.t("remote.starting")),
        (None, _) => offer(cx),
    }
}

/// What it is, and the button that starts it.
fn offer<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let point = |glyph, key| {
        row![
            icon(glyph, 18.0).color(pal.muted),
            text(cx.t(key)).size(size::BODY).width(Length::Fill),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center)
    };
    let points = column![
        point(Icon::QrCode, "party.point_code"),
        point(Icon::ListMusic, "party.point_turns"),
        point(Icon::ShieldCheck, "party.point_safe"),
    ]
    .spacing(space::M);
    let buttons = row![
        container(back(cx)).width(Length::Fill),
        primary(
            pal,
            Some(Icon::PartyPopper),
            cx.t("party.start"),
            Some(Message::Remote(RemoteMsg::StartParty)),
        ),
    ]
    .align_y(Alignment::Center);
    column![
        row![
            glyph(72.0),
            text(cx.t("party.offer"))
                .size(size::BODY + 0.5)
                .width(Length::Fill)
        ]
        .spacing(space::L)
        .align_y(Alignment::Center),
        container(points)
            .padding(space::L)
            .width(Length::Fill)
            .style(sunken(pal)),
        buttons,
    ]
    .spacing(space::L)
    .into()
}

fn back<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let words = cx.t("party.own_phone");
    link(
        pal,
        words,
        size::SMALL + 0.5,
        pal.accent_text,
        show(View::Pair),
    )
    .into()
}

fn on<'a>(
    cx: &Ctx<'a>,
    hosting: &'a Hosting,
    poster: &'a Poster,
    guests: &'a [Guest],
) -> Element<'a> {
    let pal = cx.pal;
    if poster.url.is_none() {
        return column![trouble(cx, &Problem::NoNetwork, false), ending(cx, hosting)]
            .spacing(space::L)
            .into();
    }
    let label = row![
        icon(Icon::PartyPopper, 18.0).color(ON_MEDIA),
        text(cx.t("party.scan")).size(size::BODY + 1.0).font(BOLD),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    let card = container(
        column![label, code(poster, CODE)]
            .spacing(space::M)
            .align_x(Alignment::Center),
    )
    .padding([space::L, space::XL])
    .style(festive(radius::L + 4.0));

    let copy = poster.url.clone().map(Message::CopyLink);
    let tools = row![
        secondary(
            pal,
            Some(Icon::Maximize),
            cx.t("party.large"),
            Some(show(View::Large))
        ),
        icon_button_tip(cx, Icon::Copy, 16.0, false, cx.t("party.copy"), copy),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    let mut side = column![
        text(cx.t("party.scan_desc"))
            .size(size::SMALL + 0.5)
            .color(pal.muted),
        tools,
    ]
    .spacing(space::M)
    .width(Length::Fill);
    if poster.addresses.len() > 1 {
        side = side.push(places(cx, &poster.addresses, poster.address.as_ref()));
    }
    let side = side.push(people(cx, guests));
    let foot = row![container(back(cx)).width(Length::Fill), ending(cx, hosting)]
        .spacing(space::L)
        .align_y(Alignment::Center);
    column![
        row![card, side]
            .spacing(space::XL)
            .align_y(Alignment::Start),
        foot,
    ]
    .spacing(space::L)
    .into()
}

/// The button that ends the party, then what it does and whether to.
fn ending<'a>(cx: &Ctx<'a>, hosting: &Hosting) -> Element<'a> {
    let pal = cx.pal;
    let send = |msg| Some(Message::Remote(msg));
    if !hosting.ending {
        return danger(pal, None, cx.t("party.end"), send(RemoteMsg::AskEnd(true))).into();
    }
    row![
        text(cx.t("party.end_ask"))
            .size(size::SMALL + 0.5)
            .color(pal.muted),
        secondary(
            pal,
            None,
            cx.t("action.cancel"),
            send(RemoteMsg::AskEnd(false))
        ),
        danger(pal, None, cx.t("party.end_yes"), send(RemoteMsg::EndParty)),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .into()
}

/// "3 invités".
pub fn count(cx: &Ctx<'_>, guests: &[Guest]) -> String {
    let here = guests.iter().filter(|g| g.connected).count();
    match here {
        0 => cx.t("party.nobody").to_owned(),
        n => cx.i18n.count(n, "party.guests_one", "party.guests"),
    }
}

fn people<'a>(cx: &Ctx<'a>, guests: &'a [Guest]) -> Element<'a> {
    let pal = cx.pal;
    let title = text(count(cx, guests)).size(size::LEAD).font(SEMIBOLD);
    let list = (!guests.is_empty()).then(|| {
        container(
            scrollable(
                column(guests.iter().map(|g| guest(cx, g)))
                    .padding(iced::Padding::default().right(space::M)),
            )
            .direction(style::slim())
            .style(style::scroll(pal)),
        )
        .max_height(GUESTS)
    });
    column![title, list].spacing(space::S).into()
}

/// A guest, and the button that sends them away.
pub fn guest<'a>(cx: &Ctx<'a>, guest: &'a Guest) -> Element<'a> {
    let pal = cx.pal;
    let initial = guest.name.chars().next().unwrap_or('?').to_uppercase();
    let (colour, words) = if guest.connected {
        (mix(pal.card, COLOURS[1], 0.85), pal.text)
    } else {
        (pal.hover, pal.muted)
    };
    let picture = container(
        text(initial.to_string())
            .size(size::SMALL + 0.5)
            .font(BOLD)
            .color(if guest.connected { ON_MEDIA } else { pal.muted }),
    )
    .center(30)
    .style(style::filled(colour, radius::PILL));
    let gone =
        (!guest.connected).then(|| text(cx.t("party.away")).size(size::SMALL).color(pal.muted));
    row![
        picture,
        text(ellipsize(&guest.name, 24))
            .size(size::BODY)
            .color(words),
        gone,
        gap().width(Length::Fill),
        icon_button_tip(
            cx,
            Icon::UserX,
            16.0,
            false,
            cx.t("party.send_away"),
            Some(Message::Remote(RemoteMsg::SendAway(guest.id.clone()))),
        ),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .padding([space::XS + 1.0, 0.0])
    .into()
}

/// The code as large as the window lets it be, to be scanned from across the room.
pub fn large<'a>(app: &'a App, cx: &Ctx<'a>) -> Option<Element<'a>> {
    let hosting = &app.remote.hosting;
    let (Some(party), Some(poster)) = (&hosting.party, &hosting.poster) else {
        return None;
    };
    if hosting.view != View::Large || poster.url.is_none() {
        return None;
    }
    let (title, hint) = (cx.t("party.large_title"), cx.t("party.large_hint"));
    let here = count(cx, &party.guests);
    let close = |glyph, message| {
        button(container(icon(glyph, 20.0)).center(40))
            .padding(0)
            .style(|_, status| {
                let over = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: over.then(|| alpha(ON_MEDIA, 0.2).into()),
                    text_color: ON_MEDIA,
                    border: border::rounded(radius::PILL),
                    ..button::Style::default()
                }
            })
            .on_press(message)
    };
    let top = row![
        gap().width(Length::Fill),
        close(Icon::Minimize, show(View::Party)),
        close(Icon::X, Message::CloseDialog),
    ]
    .spacing(space::S);
    let middle = responsive(move |room| {
        // Side by side when the window is wide enough: the code takes all the height.
        let wide = room.width > room.height * 1.35;
        let side = if wide {
            room.height.min(room.width * 0.6)
        } else {
            room.width.min(room.height - 150.0)
        };
        let big = (side * 0.105).clamp(26.0, 76.0);
        let words = column![
            text(title).size(big).font(BLACK).line_height(1.08),
            text(hint).size((big * 0.4).max(15.0)),
            text(here.clone()).size((big * 0.4).max(15.0)).font(BOLD),
        ]
        .spacing(big * 0.35);
        let code = code(poster, side.max(120.0));
        let both: Element<'a> = if wide {
            let words = words.width(Length::Fill);
            row![code, words]
                .spacing(big)
                .align_y(Alignment::Center)
                .into()
        } else {
            column![code, center_x(words)]
                .spacing(space::L)
                .align_x(Alignment::Center)
                .into()
        };
        container(both).center(Length::Fill).into()
    });
    let page = column![top, middle].spacing(space::S);
    let page = container(page)
        .padding(iced::Padding {
            top: space::M,
            right: space::M,
            bottom: space::XXL,
            left: space::XXL,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .style(festive(0.0));
    Some(iced::widget::opaque(page))
}
