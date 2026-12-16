//! Login screen: "Se connecter avec Deezer" or paste an ARL.
use crate::app::{Ctx, Element, LoginForm, LoginMsg, Message};
use crate::ui::style;
use crate::ui::theme::{alpha, radius, size, space, BLACK, SEMIBOLD};
use crate::ui::widgets::buttons::wide;
use crate::ui::widgets::icons::{icon, Icon};
use iced::widget::{column, container, row, rule, text, text_input};
use iced::{Alignment, Length};

pub fn view<'a>(cx: &Ctx<'a>, form: &'a LoginForm) -> Element<'a> {
    let pal = cx.pal;
    let submit =
        (!form.busy && !form.arl.trim().is_empty()).then_some(Message::Login(LoginMsg::SubmitArl));
    let arl = text_input(cx.t("login.arl_placeholder"), &form.arl)
        .on_input(|s| Message::Login(LoginMsg::ArlChanged(s)))
        .on_submit_maybe(submit.clone())
        .secure(true)
        .padding([space::M, space::L])
        .size(size::BODY)
        .style(style::field(pal));
    let or = row![
        rule::horizontal(1).style(style::divider(pal)),
        text(cx.t("login.or")).size(size::SMALL).color(pal.faint),
        rule::horizontal(1).style(style::divider(pal)),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);
    let mut card = column![
        column![
            icon(Icon::AudioLines, 44.0).color(pal.accent),
            text(cx.t("login.title")).size(size::H1).font(BLACK),
            text(cx.t("login.subtitle"))
                .size(size::BODY)
                .color(pal.muted)
                .align_x(Alignment::Center),
        ]
        .spacing(space::S)
        .width(Length::Fill)
        .align_x(Alignment::Center),
        wide(
            pal,
            true,
            Icon::LogIn,
            if form.window {
                cx.t("login.window_open")
            } else {
                cx.t("login.with_deezer")
            },
            (!form.window).then_some(Message::Login(LoginMsg::WithDeezer)),
        ),
        or,
        column![
            text(cx.t("login.paste_arl"))
                .size(size::BODY)
                .font(SEMIBOLD),
            arl,
            text(cx.t("login.arl_help"))
                .size(size::SMALL)
                .color(pal.faint),
        ]
        .spacing(space::S),
        wide(
            pal,
            false,
            Icon::KeyRound,
            if form.busy {
                cx.t("login.connecting")
            } else {
                cx.t("login.connect")
            },
            submit,
        ),
    ]
    .spacing(space::XL)
    .width(420);
    if let Some(error) = &form.error {
        card = card.push(
            container(
                row![
                    icon(Icon::CircleAlert, 16.0).color(pal.danger),
                    text(error.as_str())
                        .size(size::SMALL + 0.5)
                        .color(pal.danger)
                ]
                .spacing(space::S)
                .align_y(Alignment::Center),
            )
            .padding(space::M)
            .width(Length::Fill)
            .style(style::filled(alpha(pal.danger, 0.1), radius::M)),
        );
    }
    let disclaimer = text(cx.t("login.disclaimer"))
        .size(size::TINY + 0.5)
        .color(pal.faint)
        .align_x(Alignment::Center);
    container(
        column![
            container(card)
                .padding(space::XXL + 8.0)
                .style(style::elevated(pal)),
            container(disclaimer).max_width(460),
        ]
        .spacing(space::XL)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .style(move |theme| iced::widget::container::Style {
        border: iced::Border::default(),
        ..style::header_gradient(pal, alpha(pal.accent, 0.35))(theme)
    })
    .into()
}
