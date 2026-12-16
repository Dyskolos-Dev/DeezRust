//! The DeezRust logo: icon variants, the wordmark and the window icon.
//!
//! The artwork lives in `assets/brand/` (SVG) and `assets/brand/generated/` (PNG, made by
//! `cargo run -p deezrust --example gen_brand`); both are embedded in the exe.
use crate::app::Message;
use crate::ui::theme::{size, Pal, BOLD};
use crate::ui::widgets::buttons::link;
use crate::ui::widgets::icons::{solid, Solid};
pub use dz_core::settings::AppIcon;
use iced::widget::{column, container, row, svg, text};
use iced::{window, Alignment, Color, Element, Length, Task};

/// Rouille, the brand colour (also the default accent).
pub const ROUILLE: Color = crate::ui::theme::DEFAULT_ACCENT;

/// The wordmark, with its two capitals. The designer set it in Inter Bold at -0.05em; Inter is not
/// bundled and iced has no letter-spacing, so the app's own bold face stands in for it.
pub const WORDMARK: &str = "DeezRust";
/// The tagline, as written by the designer (it is not translated).
pub const TAGLINE: &str = "Le son, en version Rust.";

/// The author's site, where the credits line leads.
pub const AUTHOR_URL: &str = "https://dyskolos.fr";
/// The project's page, and where to report a problem.
pub const REPO_URL: &str = "https://github.com/Dyskolos-Dev/DeezRust";
pub const ISSUES_URL: &str = "https://github.com/Dyskolos-Dev/DeezRust/issues/new";

fn svg_bytes(icon: AppIcon) -> &'static [u8] {
    match icon {
        AppIcon::Signature => include_bytes!("../../../../assets/brand/icon.svg"),
        AppIcon::Dark => include_bytes!("../../../../assets/brand/icon-dark.svg"),
        AppIcon::Light => include_bytes!("../../../../assets/brand/icon-light.svg"),
        AppIcon::Tinted => include_bytes!("../../../../assets/brand/icon-tinted.svg"),
    }
}

/// The 256 px PNG, used for windows (title bar, taskbar, Alt-Tab).
fn png_bytes(icon: AppIcon) -> &'static [u8] {
    match icon {
        AppIcon::Signature => include_bytes!("../../../../assets/brand/generated/icon-256.png"),
        AppIcon::Dark => include_bytes!("../../../../assets/brand/generated/icon-dark-256.png"),
        AppIcon::Light => include_bytes!("../../../../assets/brand/generated/icon-light-256.png"),
        AppIcon::Tinted => {
            include_bytes!("../../../../assets/brand/generated/icon-tinted-256.png")
        }
    }
}

/// The 32 px PNG, for the tray (see [`dz_desktop::tray::Tray::set_icon_png`]).
pub fn tray_png(icon: AppIcon) -> &'static [u8] {
    match icon {
        AppIcon::Signature => dz_desktop::tray::ICON_SIGNATURE_PNG,
        AppIcon::Dark => dz_desktop::tray::ICON_DARK_PNG,
        AppIcon::Light => dz_desktop::tray::ICON_LIGHT_PNG,
        AppIcon::Tinted => dz_desktop::tray::ICON_TINTED_PNG,
    }
}

/// The logo in one of its flavours, as an iced SVG handle.
pub fn icon_handle(icon: AppIcon) -> svg::Handle {
    svg::Handle::from_memory(svg_bytes(icon))
}

/// The glyph alone (white, no background), to recolour with [`glyph`].
pub fn glyph_handle() -> svg::Handle {
    svg::Handle::from_memory(include_bytes!("../../../../assets/brand/glyph-mono.svg").as_slice())
}

/// The logo (default variant) as a square of `side` pixels.
pub fn logo<'a>(side: f32) -> Element<'a, Message> {
    logo_of(AppIcon::Signature, side)
}

pub fn logo_of<'a>(icon: AppIcon, side: f32) -> Element<'a, Message> {
    svg(icon_handle(icon)).width(side).height(side).into()
}

/// The glyph alone, painted in `color`, `height` pixels high.
pub fn glyph<'a>(color: Color, height: f32) -> Element<'a, Message> {
    svg(glyph_handle())
        .height(height)
        // The glyph's box is 45 x 58.
        .width(height * 45.0 / 58.0)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

/// "DeezRust", in the brand's bold.
pub fn wordmark<'a>(pal: Pal, text_size: f32) -> Element<'a, Message> {
    text(WORDMARK)
        .size(text_size)
        .font(BOLD)
        .color(pal.text)
        .into()
}

/// Logo and wordmark side by side, for the top of the sidebar; the logo alone when `narrow`.
pub fn lockup<'a>(pal: Pal, narrow: bool) -> Element<'a, Message> {
    if narrow {
        return logo(28.0);
    }
    row![logo(28.0), wordmark(pal, size::H3 + 4.0)]
        .spacing(10.0)
        .align_y(Alignment::Center)
        .into()
}

/// The big logo, the wordmark and the tagline, for the login screen.
pub fn hero<'a>(pal: Pal) -> Element<'a, Message> {
    column![
        logo(88.0),
        wordmark(pal, size::DISPLAY * 0.7),
        text(TAGLINE).size(size::BODY).color(pal.muted),
    ]
    .spacing(8.0)
    .width(Length::Fill)
    .align_x(Alignment::Center)
    .into()
}

/// "Made with <heart> by Dyskolos_": the heart in Rouille, the name opens [`AUTHOR_URL`].
pub fn credits<'a>(pal: Pal) -> Element<'a, Message> {
    let small = size::SMALL;
    row![
        text("Made with").size(small).color(pal.faint),
        solid(Solid::Heart, small + 1.0, ROUILLE),
        text("by").size(small).color(pal.faint),
        link(
            pal,
            "Dyskolos_",
            small,
            pal.muted,
            Message::OpenUrl(AUTHOR_URL.into())
        ),
    ]
    .spacing(4.0)
    .align_y(Alignment::Center)
    .into()
}

/// A square holding the glyph on a card, for covers that are missing.
pub fn cover_placeholder<'a>(pal: Pal, side: f32, radius: f32) -> Element<'a, Message> {
    container(glyph(pal.faint, side * 0.4))
        .center(side)
        .style(move |_| container::Style {
            background: Some(pal.card.into()),
            border: iced::Border {
                radius: radius.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

/// The window icon of a flavour (`None` if the embedded PNG cannot be read, which a test rules
/// out).
pub fn window_icon(icon: AppIcon) -> Option<window::Icon> {
    let rgba = image::load_from_memory_with_format(png_bytes(icon), image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (width, height) = rgba.dimensions();
    window::icon::from_rgba(rgba.into_raw(), width, height).ok()
}

/// Gives window `id` the icon `icon`, live: its title bar, the taskbar and Alt-Tab.
pub fn set_window_icon<T>(id: window::Id, icon: AppIcon) -> Task<T> {
    match window_icon(icon) {
        Some(icon) => window::set_icon(id, icon),
        None => Task::none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_flavour_has_a_window_icon_and_a_tray_icon() {
        for icon in AppIcon::ALL {
            assert!(window_icon(icon).is_some(), "{icon:?}");
            assert!(dz_desktop::tray::png_to_rgba(tray_png(icon)).is_some());
            assert!(!svg_bytes(icon).is_empty());
        }
    }

    #[test]
    fn rouille_is_the_default_accent() {
        assert_eq!(
            crate::ui::theme::to_hex(ROUILLE),
            dz_core::Settings::default().appearance.accent
        );
    }
}
