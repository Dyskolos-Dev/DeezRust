//! The DeezRust logo: icon variants, the wordmark and the window icon.
//!
//! The artwork lives in `assets/brand/` (SVG) and `assets/brand/generated/` (PNG, made by
//! `cargo run -p deezrust --example gen_brand`); both are embedded in the exe.
use crate::app::Message;
use crate::ui::theme::{size, Pal, BOLD};
use crate::ui::widgets::buttons::link;
use crate::ui::widgets::icons::{solid, Solid};
use iced::widget::{column, container, row, svg, text};
use iced::{window, Alignment, Color, Element, Length, Task};

/// Rouille, the brand colour (also the default accent).
pub const ROUILLE: Color = crate::ui::theme::DEFAULT_ACCENT;

/// The wordmark: lowercase, Inter Bold, letter-spacing -0.05em. Inter is not bundled and iced
/// has no letter-spacing, so the app's own bold face stands in for it.
pub const WORDMARK: &str = "deezrust";
/// The tagline, as written by the designer (it is not translated).
pub const TAGLINE: &str = "Le son, en version Rust.";

/// The author's site, where the credits line leads.
pub const AUTHOR_URL: &str = "https://dyskolos.fr";

/// Which flavour of the app icon to show (window, tray).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IconVariant {
    /// White glyph on the Rouille squircle: the default.
    #[default]
    Signature,
    /// Rouille glyph on an Encre squircle.
    Dark,
    /// Encre glyph on a white squircle.
    Light,
    /// Monochrome, for tinted surfaces.
    Tinted,
}

impl IconVariant {
    // Used by the "app icon" setting, which a later task adds.
    #[allow(dead_code)]
    pub const ALL: [IconVariant; 4] = [
        IconVariant::Signature,
        IconVariant::Dark,
        IconVariant::Light,
        IconVariant::Tinted,
    ];

    fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Signature => include_bytes!("../../../../assets/brand/icon.svg"),
            Self::Dark => include_bytes!("../../../../assets/brand/icon-dark.svg"),
            Self::Light => include_bytes!("../../../../assets/brand/icon-light.svg"),
            Self::Tinted => include_bytes!("../../../../assets/brand/icon-tinted.svg"),
        }
    }

    /// The 256 px PNG, used for windows (title bar, taskbar, Alt-Tab).
    fn png_bytes(self) -> &'static [u8] {
        match self {
            Self::Signature => {
                include_bytes!("../../../../assets/brand/generated/icon-256.png")
            }
            Self::Dark => {
                include_bytes!("../../../../assets/brand/generated/icon-dark-256.png")
            }
            Self::Light => {
                include_bytes!("../../../../assets/brand/generated/icon-light-256.png")
            }
            Self::Tinted => {
                include_bytes!("../../../../assets/brand/generated/icon-tinted-256.png")
            }
        }
    }

    // Used by the "app icon" setting, which a later task adds.
    #[allow(dead_code)]
    /// The 32 px PNG, for the tray (see [`dz_desktop::tray::Tray::set_icon_png`]).
    pub fn tray_png(self) -> &'static [u8] {
        match self {
            Self::Signature => dz_desktop::tray::ICON_SIGNATURE_PNG,
            Self::Dark => dz_desktop::tray::ICON_DARK_PNG,
            Self::Light => dz_desktop::tray::ICON_LIGHT_PNG,
            Self::Tinted => dz_desktop::tray::ICON_TINTED_PNG,
        }
    }
}

/// The logo of a variant as an iced SVG handle.
pub fn icon_handle(variant: IconVariant) -> svg::Handle {
    svg::Handle::from_memory(variant.svg_bytes())
}

// Used by the "app icon" setting, which a later task adds.
#[allow(dead_code)]
/// The four variants, to list them (a future "app icon" setting).
pub fn icon_handles() -> [(IconVariant, svg::Handle); 4] {
    IconVariant::ALL.map(|v| (v, icon_handle(v)))
}

/// The glyph alone (white, no background), to recolour with [`glyph`].
pub fn glyph_handle() -> svg::Handle {
    svg::Handle::from_memory(include_bytes!("../../../../assets/brand/glyph-mono.svg").as_slice())
}

/// The logo (default variant) as a square of `side` pixels.
pub fn logo<'a>(side: f32) -> Element<'a, Message> {
    logo_of(IconVariant::Signature, side)
}

pub fn logo_of<'a>(variant: IconVariant, side: f32) -> Element<'a, Message> {
    svg(icon_handle(variant)).width(side).height(side).into()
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

/// "deezrust", set in the brand's lowercase bold.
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

/// The window icon of a variant (`None` if the embedded PNG cannot be read, which a test rules
/// out).
pub fn window_icon(variant: IconVariant) -> Option<window::Icon> {
    let rgba = image::load_from_memory_with_format(variant.png_bytes(), image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (width, height) = rgba.dimensions();
    window::icon::from_rgba(rgba.into_raw(), width, height).ok()
}

// Used by the "app icon" setting, which a later task adds.
#[allow(dead_code)]
/// Gives window `id` the icon of `variant`, live. For the main window, the mini player and
/// whatever window a setting should recolour.
pub fn set_window_icon<T>(id: window::Id, variant: IconVariant) -> Task<T> {
    match window_icon(variant) {
        Some(icon) => window::set_icon(id, icon),
        None => Task::none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_has_a_window_icon_and_a_tray_icon() {
        for variant in IconVariant::ALL {
            assert!(window_icon(variant).is_some(), "{variant:?}");
            assert!(dz_desktop::tray::png_to_rgba(variant.tray_png()).is_some());
        }
        assert_eq!(icon_handles().len(), 4);
    }

    #[test]
    fn rouille_is_the_default_accent() {
        assert_eq!(
            crate::ui::theme::to_hex(ROUILLE),
            dz_core::Settings::default().appearance.accent
        );
    }
}
