//! Home and Explore: rows of sections.
use crate::app::{App, Ctx, Element, Loadable};
use crate::pages::{inset, notice, padded, page_title};
use crate::ui::theme::space;
use crate::ui::widgets::carousel::section;
use crate::ui::widgets::cover::item_card;
use crate::ui::widgets::icons::Icon;
use crate::ui::widgets::skeleton;
use dz_core::Section;
use iced::widget::{column, Column};

pub fn sections<'a>(cx: &Ctx<'a>, data: &'a Loadable<Vec<Section>>) -> Element<'a> {
    match data {
        Loadable::Loaded(sections) => Column::with_children(sections.iter().map(|s| {
            section(
                cx,
                s.title.clone(),
                s.subtitle.clone(),
                s.items.iter().map(|item| item_card(cx, item)).collect(),
                None,
            )
        }))
        .spacing(space::XXL)
        .into(),
        Loadable::Failed(error) => {
            notice(cx, Icon::CircleAlert, cx.t("error.title"), error.clone())
        }
        Loadable::Loading => column![skeleton::cards(cx, 6), skeleton::cards(cx, 6)]
            .spacing(space::XXL)
            .into(),
    }
}

pub fn home<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    padded(
        column![
            inset(page_title(cx.t("home.greeting"))),
            sections(cx, &app.home)
        ]
        .spacing(space::XL),
    )
}

pub fn explore<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    padded(
        column![
            inset(page_title(cx.t("nav.explore"))),
            sections(cx, &app.explore)
        ]
        .spacing(space::XL),
    )
}
