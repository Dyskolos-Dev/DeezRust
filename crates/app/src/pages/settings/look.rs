//! "Personnalisation": the theme and its accent, the window (title bar, app icon), the display
//! (start page, size, lists, animations), and saving or resetting the settings.
use super::sections::{s, stack, Choice};
use super::SettingsMsg;
use crate::app::{App, Ctx, Element, Message};
use crate::ui::brand;
use crate::ui::palette::{self, Preset};
use crate::ui::style;
use crate::ui::theme::{self, radius, size, space, Pal, SEMIBOLD};
use crate::ui::widgets::buttons::{danger, secondary};
use crate::ui::widgets::controls::{
    group, segmented, segmented_maybe, setting_block, setting_row, toggle_row,
};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::icons::{icon, Icon};
use dz_core::settings::{AppIcon, StartPage, ThemePreset, WindowBackdrop};
use iced::widget::{
    button, column, container, pick_list, row, space as gap, text, text_input, Column, Row,
};
use iced::{border, Alignment, Color, Element as IcedElement, Length, Padding};

/// Height of the picture of a theme.
const PREVIEW: f32 = 104.0;
/// Theme cards on one row.
const PER_ROW: usize = 3;
/// Width of an app icon tile.
const ICON_TILE: f32 = 112.0;
/// Side of the cover in the dynamic accent's preview.
const PREVIEW_COVER: f32 = 36.0;

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let a = &app.settings.appearance;
    let mut look = vec![
        themes(app, cx),
        setting_row(
            cx,
            cx.t("settings.accent"),
            Some(cx.t("settings.accent_desc")),
            accent(app, cx),
        ),
        toggle_row(
            cx,
            cx.t("settings.dynamic_accent"),
            Some(cx.t("settings.dynamic_accent_desc")),
            a.dynamic_accent,
            Some(|v| s(SettingsMsg::DynamicAccent(v))),
        ),
    ];
    if a.dynamic_accent {
        look.push(dynamic_preview(app, cx));
    }
    let mut window = vec![app_icon(app, cx)];
    // Only Windows lets the app style it.
    if cfg!(windows) {
        window.insert(0, title_bar(app, cx));
    }
    stack(vec![
        group(cx, cx.t("settings.appearance.look"), look),
        group(cx, cx.t("settings.appearance.window"), window),
        group(
            cx,
            cx.t("settings.appearance.layout"),
            vec![
                setting_row(
                    cx,
                    cx.t("settings.start_page"),
                    Some(cx.t("settings.start_page_desc")),
                    start_page(app, cx),
                ),
                setting_row(
                    cx,
                    cx.t("settings.scale"),
                    Some(cx.t("settings.scale_desc")),
                    scale(app, cx),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.compact"),
                    Some(cx.t("settings.compact_desc")),
                    a.compact_lists,
                    Some(|v| s(SettingsMsg::CompactLists(v))),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.animations"),
                    Some(cx.t("settings.animations_desc")),
                    a.animations,
                    Some(|v| s(SettingsMsg::Animations(v))),
                ),
            ],
        ),
        group(cx, cx.t("settings.backup"), backup(cx)),
    ])
}

fn theme_name(cx: &Ctx<'_>, theme: ThemePreset) -> &'static str {
    cx.t(match theme {
        ThemePreset::Dark => "settings.theme.dark",
        ThemePreset::Oled => "settings.theme.oled",
        ThemePreset::Light => "settings.theme.light",
        ThemePreset::Rouille => "settings.theme.rouille",
        ThemePreset::Midnight => "settings.theme.midnight",
        ThemePreset::System => "settings.theme.system",
    })
}

/// The name of a choice with, once chosen, a check after it (its room is kept either way: nothing
/// moves when the choice changes).
fn choice_label<'a>(cx: &Ctx<'a>, label: &'a str, chosen: bool) -> Element<'a> {
    let check: Element<'a> = if chosen {
        icon(Icon::Check, 14.0).color(cx.pal.accent).into()
    } else {
        gap().into()
    };
    row![
        text(label)
            .size(size::SMALL + 0.5)
            .font(SEMIBOLD)
            .wrapping(text::Wrapping::None),
        container(check).center(16),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center)
    .into()
}

/// The presets as cards on a grid, each with a picture of the window in its colours.
fn themes<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let chosen = app.settings.appearance.theme;
    let accent = app.accent();
    let mut cards = ThemePreset::ALL
        .into_iter()
        .map(|theme| theme_card(cx, theme, theme == chosen, accent))
        .peekable();
    let mut grid = Column::new().spacing(space::M);
    while cards.peek().is_some() {
        let line: Vec<_> = cards.by_ref().take(PER_ROW).collect();
        grid = grid.push(Row::with_children(line).spacing(space::M));
    }
    setting_block(
        cx,
        cx.t("settings.theme"),
        Some(cx.t("settings.theme_desc")),
        grid,
    )
}

fn theme_card<'a>(cx: &Ctx<'a>, theme: ThemePreset, chosen: bool, accent: Color) -> Element<'a> {
    let preview: Element<'a> = match theme {
        // Half Sombre, half Clair: whichever Windows is.
        ThemePreset::System => row![
            mock(&palette::DARK, accent, Corners::Left),
            mock(&palette::LIGHT, accent, Corners::Right),
        ]
        .into(),
        theme => mock(palette::preset(theme, true), accent, Corners::All),
    };
    let label =
        container(choice_label(cx, theme_name(cx, theme), chosen)).padding([0.0, space::XS]);
    button(column![container(preview).height(PREVIEW), label].spacing(space::S))
        .width(Length::Fill)
        .padding(space::S)
        .style(style::choice_card(cx.pal, chosen))
        .on_press(s(SettingsMsg::Theme(theme)))
        .into()
}

/// Which corners of a preview are round.
#[derive(Clone, Copy)]
enum Corners {
    All,
    Left,
    Right,
}

impl Corners {
    fn radius(self, r: f32) -> border::Radius {
        let (left, right) = match self {
            Corners::All => (r, r),
            Corners::Left => (r, 0.0),
            Corners::Right => (0.0, r),
        };
        border::Radius {
            top_left: left,
            top_right: right,
            bottom_right: right,
            bottom_left: left,
        }
    }
}

/// A rounded bar of `color`, `share` % of the width.
fn line<'a>(color: Color, share: u16, height: f32) -> Element<'a> {
    row![
        container(gap())
            .width(Length::FillPortion(share))
            .height(height)
            .style(style::filled(color, height / 2.0)),
        gap().width(Length::FillPortion(100 - share)),
    ]
    .into()
}

/// A rectangle of `color` filling its room.
fn tile<'a>(color: Color, r: f32) -> Element<'a> {
    container(gap())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::filled(color, r))
        .into()
}

/// A dot of `color`, `side` pixels wide.
fn dot<'a>(color: Color, side: f32) -> Element<'a> {
    container(gap())
        .width(side)
        .height(side)
        .style(style::filled(color, side / 2.0))
        .into()
}

/// The window in `preset`'s colours with `accent`, in small: the sidebar and its current entry,
/// a panel with a title and cards, the player bar with its progress.
fn mock<'a>(preset: &'static Preset, accent: Color, corners: Corners) -> Element<'a> {
    let p = Pal::new(preset, accent);
    let sidebar = column![
        line(p.accent, 70, 4.0),
        line(p.muted, 55, 3.0),
        line(p.muted, 65, 3.0),
        line(p.faint, 45, 3.0),
    ]
    .spacing(6)
    .width(Length::FillPortion(1))
    .padding([8.0, 6.0]);
    let cards = row![tile(p.card, 3.0), tile(p.card, 3.0), tile(p.card, 3.0)]
        .spacing(4)
        .height(Length::Fill);
    let panel = container(column![line(p.text, 55, 5.0), line(p.muted, 35, 3.0), cards].spacing(5))
        .width(Length::FillPortion(3))
        .height(Length::Fill)
        .padding(6)
        .style(move |_| container::Style {
            background: Some(p.surface.into()),
            border: iced::Border {
                color: p.panel_edge,
                width: if p.panel_edge.a > 0.0 { 1.0 } else { 0.0 },
                radius: 4.0.into(),
            },
            ..container::Style::default()
        });
    let player = row![
        container(gap())
            .width(12)
            .height(12)
            .style(style::filled(p.card, 2.0)),
        column![line(p.text, 35, 3.0), line(p.accent, 60, 2.0)]
            .spacing(3)
            .width(Length::Fill),
        dot(p.text, 10.0),
    ]
    .spacing(6)
    .padding([0.0, 6.0])
    .height(22)
    .align_y(Alignment::Center);
    let window = column![
        row![sidebar, panel]
            .spacing(2)
            .height(Length::Fill)
            .padding(Padding::default().top(4.0).right(4.0)),
        player,
    ];
    let radius = corners.radius(theme::radius::M - 2.0);
    container(window)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(p.bg.into()),
            border: iced::Border {
                radius,
                ..iced::Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// The dynamic accent at work: the cover playing, what was made of it, and the accent as it is
/// now (fading with the UI when the track changes).
fn dynamic_preview<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let (cover, status): (Element<'a>, String) = match &app.playback.track {
        None => (
            container(icon(Icon::Music, 16.0).color(pal.faint))
                .center(PREVIEW_COVER)
                .style(style::filled(pal.hover, radius::S))
                .into(),
            cx.t("settings.dynamic_accent_idle").to_owned(),
        ),
        Some(track) => {
            let md5 = &track.album.cover.md5;
            let known = if md5.is_empty() {
                Some(None)
            } else {
                app.dynamic_accent.known(md5)
            };
            let key = match known {
                None => "settings.dynamic_accent_waiting",
                Some(None) => "settings.dynamic_accent_dull",
                Some(Some(_)) => "settings.dynamic_accent_from",
            };
            (
                art(cx, &track.album.cover, PREVIEW_COVER, radius::S),
                cx.i18n.tf(key, &[("title", &track.title)]),
            )
        }
    };
    let samples = row![
        dot(pal.accent, 14.0),
        text(theme::to_hex(pal.accent))
            .size(size::SMALL)
            .font(SEMIBOLD)
            .color(pal.accent_text),
        container(line(pal.accent, 62, 4.0))
            .width(96)
            .style(style::filled(pal.border, 2.0)),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    row![
        cover,
        text(status)
            .size(size::SMALL)
            .color(pal.muted)
            .width(Length::Fill),
        samples,
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .padding(Padding {
        top: 0.0,
        bottom: space::M,
        ..Padding::ZERO
    })
    .into()
}

fn accent<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let a = &app.settings.appearance;
    let pal = cx.pal;
    let swatches = row(theme::ACCENTS.iter().map(|hex| {
        let color = theme::parse_hex(hex).unwrap_or(theme::DEFAULT_ACCENT);
        let selected = a.accent.eq_ignore_ascii_case(hex);
        button(
            container(if selected {
                IcedElement::from(icon(Icon::Check, 14.0).color(theme::on_color(color)))
            } else {
                gap().into()
            })
            .center(26),
        )
        .padding(0)
        .style(style::swatch(pal, color, selected))
        .on_press(s(SettingsMsg::Accent((*hex).to_owned())))
        .into()
    }))
    .spacing(space::S)
    .align_y(Alignment::Center);
    let hex = text_input("#A238FF", &app.accent_input)
        .on_input(Message::AccentInput)
        .width(104)
        .padding([space::XS + 2.0, space::M])
        .size(size::SMALL + 0.5)
        .style(style::field(pal));
    row![swatches, hex]
        .spacing(space::L)
        .align_y(Alignment::Center)
        .into()
}

/// The title bar's material; greyed out where Windows has none.
fn title_bar<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let available = app.materials != Some(false);
    let shown = if available {
        app.settings.appearance.backdrop
    } else {
        WindowBackdrop::None
    };
    let options = WindowBackdrop::ALL
        .into_iter()
        .map(|b| {
            let key = match b {
                WindowBackdrop::None => "settings.title_bar.none",
                WindowBackdrop::Mica => "settings.title_bar.mica",
                WindowBackdrop::Acrylic => "settings.title_bar.acrylic",
            };
            (b, cx.t(key).to_owned())
        })
        .collect();
    let choose = available.then_some(|b| s(SettingsMsg::Backdrop(b)));
    let description = if available {
        "settings.title_bar_desc"
    } else {
        "settings.title_bar_unavailable"
    };
    setting_row(
        cx,
        cx.t("settings.title_bar"),
        Some(cx.t(description)),
        segmented_maybe(cx, options, shown, choose),
    )
}

fn icon_name(cx: &Ctx<'_>, icon: AppIcon) -> &'static str {
    cx.t(match icon {
        AppIcon::Signature => "settings.app_icon.signature",
        AppIcon::Dark => "settings.app_icon.dark",
        AppIcon::Light => "settings.app_icon.light",
        AppIcon::Tinted => "settings.app_icon.tinted",
    })
}

/// The four flavours of the logo as tiles, and what they do not change.
fn app_icon<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let chosen = app.settings.appearance.app_icon;
    let tiles = row(AppIcon::ALL.into_iter().map(|flavour| {
        let selected = flavour == chosen;
        button(
            column![
                brand::logo_of(flavour, 48.0),
                choice_label(cx, icon_name(cx, flavour), selected)
            ]
            .spacing(space::S)
            .width(Length::Fill)
            .align_x(Alignment::Center),
        )
        .width(ICON_TILE)
        .padding([space::M, space::S])
        .style(style::choice_card(cx.pal, selected))
        .on_press(s(SettingsMsg::AppIcon(flavour)))
        .into()
    }))
    .spacing(space::S);
    let note = row![
        icon(Icon::Info, 14.0).color(cx.pal.muted),
        text(cx.t("settings.app_icon.note"))
            .size(size::SMALL)
            .color(cx.pal.muted),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    setting_block(
        cx,
        cx.t("settings.app_icon"),
        Some(cx.t("settings.app_icon_desc")),
        column![tiles, note].spacing(space::M),
    )
}

fn start_page<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let pages: Vec<Choice<StartPage>> = StartPage::ALL
        .into_iter()
        .map(|page| Choice {
            value: page,
            label: cx
                .t(match page {
                    StartPage::Home => "nav.home",
                    StartPage::Flow => "settings.start_page.flow",
                    StartPage::Library => "settings.start_page.library",
                    StartPage::Search => "nav.search",
                    StartPage::Downloaded => "nav.downloaded",
                    StartPage::Last => "settings.start_page.last",
                })
                .to_owned(),
        })
        .collect();
    let current = app.settings.appearance.start_page;
    let selected = pages.iter().find(|c| c.value == current).cloned();
    pick_list(pages, selected, |c: Choice<StartPage>| {
        s(SettingsMsg::StartPage(c.value))
    })
    .width(220)
    .text_size(size::BODY)
    .padding([space::S, space::M])
    .style(style::pick(pal))
    .menu_style(style::pick_menu(pal))
    .into()
}

fn scale<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let percent = |v: f32| (v * 100.0).round() as u32;
    segmented(
        cx,
        [0.9f32, 1.0, 1.1, 1.25, 1.5]
            .iter()
            .map(|v| (percent(*v), format!("{} %", percent(*v))))
            .collect(),
        percent(app.settings.appearance.scale),
        |v| s(SettingsMsg::Scale(v as f32 / 100.0)),
    )
}

/// Export and import every setting; put the look back as it was.
fn backup<'a>(cx: &Ctx<'a>) -> Vec<Element<'a>> {
    let pal = cx.pal;
    let transfer = row![
        secondary(
            pal,
            Some(Icon::FileUp),
            cx.t("settings.backup.export"),
            Some(Message::ExportSettings)
        ),
        secondary(
            pal,
            Some(Icon::FileDown),
            cx.t("settings.backup.import"),
            Some(Message::ImportSettings)
        ),
    ]
    .spacing(space::S);
    vec![
        setting_row(
            cx,
            cx.t("settings.backup.transfer"),
            Some(cx.t("settings.backup.transfer_desc")),
            transfer,
        ),
        setting_row(
            cx,
            cx.t("settings.reset_look"),
            Some(cx.t("settings.reset_look_desc")),
            danger(
                pal,
                Some(Icon::RotateCcw),
                cx.t("settings.reset_look.button"),
                Some(Message::AskResetLook),
            ),
        ),
    ]
}
