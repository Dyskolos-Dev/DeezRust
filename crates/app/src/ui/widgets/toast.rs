//! Toasts: short notices stacked bottom-right, above the player bar.
use crate::app::{Ctx, Element, Message, Toast, ToastKind};
use crate::ui::style;
use crate::ui::theme::{layout, size, space};
use crate::ui::widgets::buttons::icon_button;
use crate::ui::widgets::icons::{icon, Icon};
use iced::widget::{column, container, row, text};
use iced::{Alignment, Length};

pub fn toasts<'a>(cx: &Ctx<'a>, list: &'a [Toast]) -> Element<'a> {
    let items = list.iter().map(|t| {
        let (glyph, color) = match t.kind {
            ToastKind::Info => (Icon::Info, cx.pal.accent),
            ToastKind::Success => (Icon::CircleCheck, cx.pal.success),
            ToastKind::Error => (Icon::CircleAlert, cx.pal.danger),
        };
        container(
            row![
                icon(glyph, 18.0).color(color),
                text(t.text.as_str()).size(size::BODY).width(Length::Fill),
                icon_button(
                    cx.pal,
                    Icon::X,
                    14.0,
                    false,
                    Some(Message::DismissToast(t.id))
                ),
            ]
            .spacing(space::M)
            .align_y(Alignment::Center),
        )
        .width(340)
        .padding([space::M, space::L])
        .style(style::elevated(cx.pal))
        .into()
    });
    container(column(items).spacing(space::S).align_x(Alignment::End))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(iced::Padding::new(space::XL).bottom(layout::PLAYER_BAR + space::L))
        .into()
}
