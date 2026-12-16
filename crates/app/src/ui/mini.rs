//! The mini-player: a small always-on-top window with the cover, the track and the controls.
use crate::app::{App, Element, Message};
use crate::ui::player_bar::{seek_bar, transport};
use crate::ui::style;
use crate::ui::theme::{radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::icon_button;
use crate::ui::widgets::cover::art;
use crate::ui::widgets::ellipsize;
use crate::ui::widgets::icons::Icon;
use iced::widget::{column, container, mouse_area, row, space as gap, text};
use iced::{Alignment, Length};

pub fn view(app: &App) -> Element<'_> {
    let cx = app.ctx();
    let pal = cx.pal;
    let (cover, title, artist): (Element<'_>, String, String) = match &app.playback.track {
        Some(t) => (
            art(&cx, &t.album.cover, 96.0, radius::M),
            t.title.clone(),
            t.artist_names(),
        ),
        None => (
            art(&cx, &dz_core::Picture::default(), 96.0, radius::M),
            cx.t("player.nothing").to_owned(),
            String::new(),
        ),
    };
    let tint = app
        .playback
        .track
        .as_ref()
        .and_then(|t| cx.images.color(&t.album.cover))
        .map(|c| pal.tint(c))
        .unwrap_or(pal.surface);
    let content = row![
        cover,
        column![
            row![
                column![
                    text(ellipsize(&title, 28))
                        .size(size::BODY)
                        .font(SEMIBOLD)
                        .wrapping(text::Wrapping::None),
                    text(ellipsize(&artist, 34))
                        .size(size::SMALL)
                        .color(pal.muted)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(space::XXS)
                .width(Length::Fill),
                icon_button(pal, Icon::Maximize2, 14.0, false, Some(Message::ToggleMini)),
            ]
            .align_y(Alignment::Start),
            gap().height(Length::Fill),
            container(transport(app, &cx, false)).center_x(Length::Fill),
            seek_bar(app, &cx, false),
        ]
        .spacing(space::XXS)
        .height(Length::Fill),
    ]
    .spacing(space::M)
    .height(Length::Fill);
    mouse_area(
        container(content)
            .padding(space::M + 2.0)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |theme| {
                let mut s = style::header_gradient(pal, tint)(theme);
                s.border = iced::Border {
                    color: pal.border,
                    width: 1.0,
                    radius: 0.0.into(),
                };
                s
            }),
    )
    .on_press(Message::MiniDrag)
    .into()
}
