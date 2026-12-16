//! Widget styles built from a [`Pal`]. Each function returns a closure for `.style(…)`.
use super::theme::{alpha, mix, on_color, radius, Pal, ON_MEDIA};
use iced::widget::{
    button, container, overlay::menu, pick_list, progress_bar, rule, scrollable,
    slider as slider_w, text_input, toggler,
};
use iced::{border, Background, Border, Color, Shadow, Theme, Vector};

type ButtonStyle = Box<dyn Fn(&Theme, button::Status) -> button::Style>;

fn btn(background: Option<Color>, text: Color, radius: f32) -> button::Style {
    button::Style {
        background: background.map(Background::Color),
        text_color: text,
        border: border::rounded(radius),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Transparent until hovered: icon buttons, list rows, menu items.
pub fn ghost(p: Pal, r: f32) -> ButtonStyle {
    Box::new(move |_, status| match status {
        button::Status::Active => btn(None, p.text, r),
        button::Status::Hovered => btn(Some(p.hover), p.text, r),
        button::Status::Pressed => btn(Some(p.pressed), p.text, r),
        button::Status::Disabled => btn(None, p.faint, r),
    })
}

/// Icon-only control: muted, brightens on hover, accent when `on`.
pub fn icon(p: Pal, on: bool) -> ButtonStyle {
    Box::new(move |_, status| {
        let base = if on { p.accent } else { p.muted };
        match status {
            button::Status::Active => btn(None, base, radius::PILL),
            button::Status::Hovered => btn(
                Some(p.hover),
                if on { p.accent_hover } else { p.text },
                radius::PILL,
            ),
            button::Status::Pressed => btn(Some(p.pressed), p.text, radius::PILL),
            button::Status::Disabled => btn(None, alpha(p.faint, 0.6), radius::PILL),
        }
    })
}

/// Filled accent button.
pub fn primary(p: Pal) -> ButtonStyle {
    Box::new(move |_, status| {
        let mut s = match status {
            button::Status::Active => btn(Some(p.accent), p.on_accent, radius::PILL),
            button::Status::Hovered => btn(Some(p.accent_hover), p.on_accent, radius::PILL),
            button::Status::Pressed => {
                btn(Some(mix(p.accent, p.bg, 0.2)), p.on_accent, radius::PILL)
            }
            button::Status::Disabled => btn(
                Some(alpha(p.accent, 0.35)),
                alpha(p.on_accent, 0.6),
                radius::PILL,
            ),
        };
        if matches!(status, button::Status::Hovered) {
            s.shadow = Shadow {
                color: alpha(p.accent, 0.45),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 16.0,
            };
        }
        s
    })
}

/// Outlined secondary button.
pub fn secondary(p: Pal) -> ButtonStyle {
    Box::new(move |_, status| {
        let mut s = match status {
            button::Status::Active => btn(None, p.text, radius::PILL),
            button::Status::Hovered => btn(Some(p.hover), p.text, radius::PILL),
            button::Status::Pressed => btn(Some(p.pressed), p.text, radius::PILL),
            button::Status::Disabled => btn(None, p.faint, radius::PILL),
        };
        s.border = Border {
            color: if matches!(status, button::Status::Hovered) {
                p.muted
            } else {
                p.border
            },
            width: 1.0,
            radius: radius::PILL.into(),
        };
        s
    })
}

/// Danger outlined button.
pub fn danger(p: Pal) -> ButtonStyle {
    Box::new(move |_, status| {
        let mut s = match status {
            button::Status::Hovered | button::Status::Pressed => {
                btn(Some(alpha(p.danger, 0.12)), p.danger, radius::PILL)
            }
            _ => btn(None, p.danger, radius::PILL),
        };
        s.border = Border {
            color: alpha(p.danger, 0.5),
            width: 1.0,
            radius: radius::PILL.into(),
        };
        s
    })
}

/// Sidebar entry or tab; `active` shows the selection.
pub fn nav(p: Pal, active: bool) -> ButtonStyle {
    Box::new(move |_, status| {
        let text = if active { p.text } else { p.muted };
        match (active, status) {
            (true, _) => btn(Some(p.hover), text, radius::M),
            (false, button::Status::Hovered) => {
                btn(Some(alpha(p.hover, p.hover.a * 0.7)), p.text, radius::M)
            }
            (false, button::Status::Pressed) => btn(Some(p.pressed), p.text, radius::M),
            _ => btn(None, text, radius::M),
        }
    })
}

/// Pill chip (filters, settings sections, search tabs).
pub fn chip(p: Pal, active: bool) -> ButtonStyle {
    Box::new(move |_, status| match (active, status) {
        (true, _) => btn(Some(p.text), p.surface, radius::PILL),
        (false, button::Status::Hovered) => btn(Some(p.pressed), p.text, radius::PILL),
        _ => btn(Some(p.card), p.text, radius::PILL),
    })
}

/// One option of a segmented control.
pub fn segment(p: Pal, active: bool) -> ButtonStyle {
    Box::new(move |_, status| {
        let mut s = match (active, status) {
            (true, button::Status::Disabled) => btn(Some(p.elevated), p.faint, radius::S),
            (true, _) => btn(Some(p.elevated), p.text, radius::S),
            (false, button::Status::Hovered) => btn(Some(p.hover), p.text, radius::S),
            (false, button::Status::Disabled) => btn(None, p.faint, radius::S),
            _ => btn(None, p.muted, radius::S),
        };
        if active {
            s.shadow = Shadow {
                color: alpha(p.shade, 0.25),
                offset: Vector::new(0.0, 1.0),
                blur_radius: 4.0,
            };
        }
        s
    })
}

/// A choice shown as a picture (theme previews, app icons): outlined, in the accent once chosen.
pub fn choice_card(p: Pal, chosen: bool) -> ButtonStyle {
    Box::new(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let mut s = btn(hovered.then_some(p.hover), p.text, radius::L);
        s.border = Border {
            color: match (chosen, hovered) {
                (true, _) => p.accent,
                (false, true) => p.muted,
                (false, false) => p.border,
            },
            width: 2.0,
            radius: radius::L.into(),
        };
        s
    })
}

/// Text that reads as a link: `muted` until hovered.
pub fn link(p: Pal, color: Color) -> ButtonStyle {
    Box::new(move |_, status| match status {
        button::Status::Hovered | button::Status::Pressed => btn(None, p.text, 0.0),
        _ => btn(None, color, 0.0),
    })
}

/// A whole card is clickable: lifts slightly on hover.
pub fn card(p: Pal) -> ButtonStyle {
    Box::new(move |_, status| match status {
        button::Status::Hovered | button::Status::Pressed => btn(Some(p.card), p.text, radius::L),
        _ => btn(None, p.text, radius::L),
    })
}

/// Track rows: hover tint, accent text for the playing row.
pub fn row(p: Pal, playing: bool) -> ButtonStyle {
    Box::new(move |_, status| {
        let text = if playing { p.accent_text } else { p.text };
        match status {
            button::Status::Hovered => btn(Some(p.hover), text, radius::S),
            button::Status::Pressed => btn(Some(p.pressed), text, radius::S),
            _ => btn(None, text, radius::S),
        }
    })
}

/// A colour swatch for the accent picker.
pub fn swatch(p: Pal, color: Color, selected: bool) -> ButtonStyle {
    Box::new(move |_, status| button::Style {
        background: Some(Background::Color(color)),
        text_color: on_color(color),
        border: Border {
            color: if selected {
                p.text
            } else if matches!(status, button::Status::Hovered) {
                p.muted
            } else {
                Color::TRANSPARENT
            },
            width: 2.0,
            radius: radius::PILL.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    })
}

/// The round play button over covers and in headers.
pub fn fab(p: Pal) -> ButtonStyle {
    Box::new(move |_, status| {
        let bg = match status {
            button::Status::Hovered => p.accent_hover,
            button::Status::Pressed => mix(p.accent, p.bg, 0.2),
            _ => p.accent,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: p.on_accent,
            border: border::rounded(radius::PILL),
            shadow: Shadow {
                color: alpha(p.shade, 0.35),
                offset: Vector::new(0.0, 6.0),
                blur_radius: 14.0,
            },
            snap: true,
        }
    })
}

/// The play/pause button of the player bar: inverted (text colour) disc.
pub fn transport(p: Pal) -> ButtonStyle {
    Box::new(move |_, status| {
        let bg = match status {
            button::Status::Hovered => mix(p.text, p.accent, 0.25),
            button::Status::Pressed => p.muted,
            _ => p.text,
        };
        btn(Some(bg), p.bg, radius::PILL)
    })
}

pub fn panel(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.surface)),
        border: Border {
            color: p.panel_edge,
            width: if p.panel_edge.a > 0.0 { 1.0 } else { 0.0 },
            radius: radius::L.into(),
        },
        text_color: Some(p.text),
        ..container::Style::default()
    }
}

pub fn bg(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.bg)),
        text_color: Some(p.text),
        ..container::Style::default()
    }
}

pub fn card_box(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.card)),
        border: border::rounded(radius::L),
        ..container::Style::default()
    }
}

pub fn elevated(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.elevated)),
        border: Border {
            color: p.border,
            width: 1.0,
            radius: radius::M.into(),
        },
        shadow: Shadow {
            color: alpha(p.shade, if p.dark { 0.5 } else { 0.18 }),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
        text_color: Some(p.text),
        snap: true,
    }
}

/// The surface of context menus: clearly lighter than the window in the dark themes, white in
/// the light one, with a visible edge and a deep shadow.
pub fn menu(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.menu)),
        border: Border {
            color: p.edge,
            width: 1.0,
            radius: radius::M.into(),
        },
        shadow: Shadow {
            color: alpha(p.shade, if p.dark { 0.6 } else { 0.2 }),
            offset: Vector::new(0.0, 10.0),
            blur_radius: 30.0,
        },
        text_color: Some(p.text),
        snap: true,
    }
}

/// An entry of a context menu: an accent tint on hover (red for a destructive one).
pub fn menu_item(p: Pal, danger: bool) -> ButtonStyle {
    Box::new(move |_, status| {
        let (tint, text) = if danger {
            (p.danger, p.danger)
        } else {
            (p.accent, p.text)
        };
        let strength = if p.dark { 1.0 } else { 0.75 };
        match status {
            button::Status::Hovered => btn(Some(alpha(tint, 0.2 * strength)), text, radius::S),
            button::Status::Pressed => btn(Some(alpha(tint, 0.3 * strength)), text, radius::S),
            button::Status::Disabled => btn(None, p.faint, radius::S),
            button::Status::Active => btn(None, text, radius::S),
        }
    })
}

pub fn menu_divider(p: Pal) -> impl Fn(&Theme) -> rule::Style {
    move |_| rule::Style {
        color: alpha(p.edge, p.edge.a * 0.7),
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

/// A translucent panel over the full-screen player's backdrop.
pub fn glass(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(p.glass, 0.07 * p.text.a))),
        border: Border {
            color: alpha(p.glass, 0.1 * p.text.a),
            width: 1.0,
            radius: radius::L.into(),
        },
        text_color: Some(p.text),
        ..container::Style::default()
    }
}

/// One option of the full-screen player's cover / lyrics switch.
pub fn glass_segment(p: Pal, active: bool) -> ButtonStyle {
    Box::new(move |_, status| {
        let a = p.text.a;
        match (active, status) {
            (true, _) => btn(Some(alpha(p.glass, 0.2 * a)), p.text, radius::L - 3.0),
            (false, button::Status::Hovered) => {
                btn(Some(alpha(p.glass, 0.08 * a)), p.text, radius::L - 3.0)
            }
            (false, button::Status::Disabled) => btn(None, p.faint, radius::L - 3.0),
            _ => btn(None, p.muted, radius::L - 3.0),
        }
    })
}

/// A row of the full-screen player's "up next" list.
pub fn glass_row(p: Pal) -> ButtonStyle {
    Box::new(move |_, status| {
        let a = p.text.a;
        match status {
            button::Status::Hovered => btn(Some(alpha(p.glass, 0.09 * a)), p.text, radius::M),
            button::Status::Pressed => btn(Some(alpha(p.glass, 0.14 * a)), p.text, radius::M),
            _ => btn(None, p.text, radius::M),
        }
    })
}

pub fn segmented_track(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.bg)),
        border: border::rounded(radius::M),
        ..container::Style::default()
    }
}

/// The dim behind a dialog.
pub fn scrim(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(p.shade, 0.55))),
        ..container::Style::default()
    }
}

/// A tile of a fixed colour (search genres): lighter under the mouse.
pub fn media_tile(color: Color) -> ButtonStyle {
    Box::new(move |_, status| {
        let fill = match status {
            button::Status::Hovered | button::Status::Pressed => mix(color, ON_MEDIA, 0.1),
            _ => color,
        };
        btn(Some(fill), ON_MEDIA, radius::L)
    })
}

pub fn filled(color: Color, r: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color)),
        border: border::rounded(r),
        ..container::Style::default()
    }
}

/// A vertical fade from `top` into the panel colour, behind page headers.
pub fn header_gradient(p: Pal, top: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let gradient = iced::gradient::Linear::new(iced::Radians(std::f32::consts::PI))
            .add_stop(0.0, top)
            .add_stop(1.0, p.surface);
        container::Style {
            background: Some(Background::Gradient(gradient.into())),
            border: Border {
                radius: border::Radius {
                    top_left: radius::L,
                    top_right: radius::L,
                    bottom_right: 0.0,
                    bottom_left: 0.0,
                },
                ..Border::default()
            },
            text_color: Some(p.text),
            ..container::Style::default()
        }
    }
}

pub fn badge(p: Pal) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(p.muted, 0.25))),
        border: border::rounded(3.0),
        text_color: Some(p.muted),
        ..container::Style::default()
    }
}

pub fn input(p: Pal) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| text_input::Style {
        background: Background::Color(p.card),
        border: Border {
            color: match status {
                text_input::Status::Focused { .. } => p.accent,
                text_input::Status::Hovered => p.faint,
                _ => p.border,
            },
            width: 1.0,
            radius: radius::PILL.into(),
        },
        icon: p.muted,
        placeholder: p.faint,
        value: p.text,
        selection: alpha(p.accent, 0.4),
    }
}

/// Square-ish text field (forms).
pub fn field(p: Pal) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |theme, status| text_input::Style {
        border: Border {
            radius: radius::M.into(),
            ..input(p)(theme, status).border
        },
        ..input(p)(theme, status)
    }
}

pub fn slider(p: Pal, handle_always: bool) -> impl Fn(&Theme, slider_w::Status) -> slider_w::Style {
    move |_, status| {
        let active = !matches!(status, slider_w::Status::Active);
        let fill = if active { p.accent } else { p.text };
        slider_w::Style {
            rail: slider_w::Rail {
                backgrounds: (
                    Background::Color(fill),
                    Background::Color(alpha(p.muted, 0.3)),
                ),
                width: 4.0,
                border: border::rounded(2.0),
            },
            handle: slider_w::Handle {
                shape: slider_w::HandleShape::Circle {
                    radius: if active || handle_always { 6.0 } else { 0.0 },
                },
                background: Background::Color(p.text),
                border_width: 0.0,
                border_color: Color::TRANSPARENT,
            },
        }
    }
}

pub fn toggle(p: Pal) -> impl Fn(&Theme, toggler::Status) -> toggler::Style {
    move |_, status| {
        let (on, hovered, disabled) = match status {
            toggler::Status::Active { is_toggled } => (is_toggled, false, false),
            toggler::Status::Hovered { is_toggled } => (is_toggled, true, false),
            toggler::Status::Disabled { is_toggled } => (is_toggled, false, true),
        };
        let background = match (on, hovered) {
            (true, false) => p.accent,
            (true, true) => p.accent_hover,
            (false, false) => alpha(p.muted, 0.35),
            (false, true) => alpha(p.muted, 0.5),
        };
        toggler::Style {
            background: Background::Color(if disabled {
                alpha(background, 0.4)
            } else {
                background
            }),
            background_border_width: 0.0,
            background_border_color: Color::TRANSPARENT,
            foreground: Background::Color(p.knob),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(p.text),
            border_radius: None,
            padding_ratio: 0.12,
        }
    }
}

/// A slim vertical scrollbar.
pub fn slim() -> scrollable::Direction {
    scrollable::Direction::Vertical(
        scrollable::Scrollbar::new()
            .width(6)
            .scroller_width(6)
            .margin(2),
    )
}

/// For narrow lists: the scrollbar only shows while the mouse is over the list.
pub fn scroll_quiet(p: Pal) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let mut s = scroll(p)(theme, status);
        if matches!(status, scrollable::Status::Active { .. }) {
            s.vertical_rail.scroller.background = Background::Color(Color::TRANSPARENT);
        }
        s
    }
}

pub fn scroll(p: Pal) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let hovered = matches!(
            status,
            scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. }
        );
        let rail = scrollable::Rail {
            background: None,
            border: border::rounded(radius::PILL),
            scroller: scrollable::Scroller {
                background: Background::Color(if hovered {
                    alpha(p.muted, 0.45)
                } else {
                    alpha(p.muted, 0.18)
                }),
                border: border::rounded(radius::PILL),
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
            auto_scroll: scrollable::default(theme, status).auto_scroll,
        }
    }
}

pub fn pick(p: Pal) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
    move |_, status| pick_list::Style {
        text_color: p.text,
        placeholder_color: p.faint,
        handle_color: p.muted,
        background: Background::Color(p.card),
        border: Border {
            color: match status {
                pick_list::Status::Hovered | pick_list::Status::Opened { .. } => p.faint,
                _ => p.border,
            },
            width: 1.0,
            radius: radius::M.into(),
        },
    }
}

pub fn pick_menu(p: Pal) -> impl Fn(&Theme) -> menu::Style {
    move |_| menu::Style {
        background: Background::Color(p.elevated),
        border: Border {
            color: p.border,
            width: 1.0,
            radius: radius::M.into(),
        },
        text_color: p.text,
        selected_text_color: p.on_accent,
        selected_background: Background::Color(p.accent),
        shadow: Shadow {
            color: alpha(p.shade, 0.4),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
    }
}

pub fn progress(p: Pal, color: Color) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_| progress_bar::Style {
        background: Background::Color(alpha(p.muted, 0.2)),
        bar: Background::Color(color),
        border: border::rounded(radius::PILL),
    }
}

pub fn divider(p: Pal) -> impl Fn(&Theme) -> rule::Style {
    move |_| rule::Style {
        color: p.border,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}
