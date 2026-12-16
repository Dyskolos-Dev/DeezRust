//! Design tokens: palettes, accent, spacing, radii and type scale.
use iced::font::Weight;
use iced::theme::Palette;
use iced::{Color, Font, Theme};

/// The colours of one theme (dark or light) with its accent. `Copy`, so style closures can
/// capture it by value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pal {
    pub dark: bool,
    /// Window background: sidebar and player bar.
    pub bg: Color,
    /// Main content panels.
    pub surface: Color,
    /// Cards, inputs, rails.
    pub card: Color,
    /// Menus, popovers, toasts.
    pub elevated: Color,
    pub hover: Color,
    pub pressed: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub accent_hover: Color,
    /// Text on top of the accent.
    pub on_accent: Color,
    pub danger: Color,
    pub success: Color,
    pub warning: Color,
}

impl Pal {
    pub fn new(dark: bool, accent: Color) -> Self {
        let base = if dark {
            Pal {
                dark,
                bg: rgb(0x0B, 0x0A, 0x0F),
                surface: rgb(0x15, 0x13, 0x1A),
                card: rgb(0x1E, 0x1B, 0x24),
                elevated: rgb(0x27, 0x24, 0x2F),
                hover: Color::from_rgba(1.0, 1.0, 1.0, 0.06),
                pressed: Color::from_rgba(1.0, 1.0, 1.0, 0.11),
                border: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                text: rgb(0xF4, 0xF2, 0xF7),
                muted: rgb(0xA9, 0xA4, 0xB5),
                faint: rgb(0x6F, 0x6A, 0x7C),
                accent,
                accent_hover: accent,
                on_accent: Color::WHITE,
                danger: rgb(0xF0, 0x5A, 0x6A),
                success: rgb(0x3D, 0xD6, 0x8C),
                warning: rgb(0xF5, 0xB7, 0x4A),
            }
        } else {
            Pal {
                dark,
                bg: rgb(0xEE, 0xEC, 0xF3),
                surface: rgb(0xFF, 0xFF, 0xFF),
                card: rgb(0xF5, 0xF3, 0xF9),
                elevated: rgb(0xFF, 0xFF, 0xFF),
                hover: Color::from_rgba(0.0, 0.0, 0.0, 0.05),
                pressed: Color::from_rgba(0.0, 0.0, 0.0, 0.09),
                border: Color::from_rgba(0.0, 0.0, 0.0, 0.09),
                text: rgb(0x17, 0x15, 0x1D),
                muted: rgb(0x5D, 0x59, 0x69),
                faint: rgb(0x99, 0x95, 0xA5),
                accent,
                accent_hover: accent,
                on_accent: Color::WHITE,
                danger: rgb(0xD9, 0x30, 0x45),
                success: rgb(0x16, 0x9C, 0x5B),
                warning: rgb(0xC7, 0x84, 0x10),
            }
        };
        Pal {
            accent_hover: if dark {
                mix(accent, Color::WHITE, 0.14)
            } else {
                mix(accent, Color::BLACK, 0.10)
            },
            on_accent: if luminance(accent) > 0.55 {
                rgb(0x10, 0x0E, 0x14)
            } else {
                Color::WHITE
            },
            ..base
        }
    }

    /// The iced theme for these colours (used by widgets we do not style ourselves).
    pub fn theme(&self) -> Theme {
        Theme::custom(
            if self.dark {
                "DeezRust Dark"
            } else {
                "DeezRust Light"
            },
            Palette {
                background: self.surface,
                text: self.text,
                primary: self.accent,
                success: self.success,
                warning: self.warning,
                danger: self.danger,
            },
        )
    }

    /// The same colours seen through `opacity` (0 to 1): a view fading in or out.
    pub fn faded(self, opacity: f32) -> Self {
        let f = |c: Color| Color {
            a: c.a * opacity,
            ..c
        };
        Pal {
            dark: self.dark,
            bg: f(self.bg),
            surface: f(self.surface),
            card: f(self.card),
            elevated: f(self.elevated),
            hover: f(self.hover),
            pressed: f(self.pressed),
            border: f(self.border),
            text: f(self.text),
            muted: f(self.muted),
            faint: f(self.faint),
            accent: f(self.accent),
            accent_hover: f(self.accent_hover),
            on_accent: f(self.on_accent),
            danger: f(self.danger),
            success: f(self.success),
            warning: f(self.warning),
        }
    }

    /// A colour derived from artwork, toned for a header gradient on this theme.
    pub fn tint(&self, color: Color) -> Color {
        if self.dark {
            mix(color, Color::BLACK, 0.35)
        } else {
            mix(color, Color::WHITE, 0.45)
        }
    }
}

/// Preset accents offered in the settings.
pub const ACCENTS: &[&str] = &[
    "#FF4F1F", "#A238FF", "#EF5466", "#3B82F6", "#14B8A6", "#22C55E", "#F97316", "#EAB308",
    "#EC4899",
];

/// Rouille, the logo's colour (the default of `Appearance.accent`).
pub const DEFAULT_ACCENT: Color = Color {
    r: 1.0,
    g: 0x4F as f32 / 255.0,
    b: 0x1F as f32 / 255.0,
    a: 1.0,
};

pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

/// Parses `#RRGGBB` (or `RRGGBB`).
pub fn parse_hex(s: &str) -> Option<Color> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub fn to_hex(c: Color) -> String {
    let [r, g, b, _] = c.into_rgba8();
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

pub fn alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

pub fn luminance(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

/// Spacing scale, in logical pixels.
pub mod space {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
    pub const XXXL: f32 = 48.0;
}

/// Corner radii.
pub mod radius {
    pub const S: f32 = 6.0;
    pub const M: f32 = 10.0;
    pub const L: f32 = 14.0;
    pub const PILL: f32 = 999.0;
}

/// Type scale.
pub mod size {
    pub const TINY: f32 = 11.0;
    pub const SMALL: f32 = 12.5;
    pub const BODY: f32 = 14.0;
    pub const LEAD: f32 = 16.0;
    pub const H3: f32 = 18.0;
    pub const H2: f32 = 24.0;
    pub const H1: f32 = 34.0;
    pub const DISPLAY: f32 = 56.0;
}

/// Fixed layout sizes.
pub mod layout {
    pub const SIDEBAR: f32 = 248.0;
    pub const PLAYER_BAR: f32 = 88.0;
    pub const SIDE_PANEL: f32 = 360.0;
    pub const CARD: f32 = 176.0;
    pub const CARD_PADDING: f32 = 10.0;
    pub const HEADER_ART: f32 = 224.0;
    pub const ROW: f32 = 56.0;
    pub const ROW_COMPACT: f32 = 38.0;
}

pub const FONT: Font = Font::with_name("Segoe UI");

pub const SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..FONT
};

pub const BOLD: Font = Font {
    weight: Weight::Bold,
    ..FONT
};

pub const BLACK: Font = Font {
    weight: Weight::Black,
    ..FONT
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        assert_eq!(to_hex(parse_hex("#A238FF").unwrap()), "#A238FF");
        assert_eq!(to_hex(parse_hex("14b8a6").unwrap()), "#14B8A6");
        assert!(parse_hex("#12345").is_none());
        assert!(parse_hex("zzzzzz").is_none());
        assert_eq!(to_hex(DEFAULT_ACCENT), "#FF4F1F");
    }

    #[test]
    fn text_on_accent_is_readable() {
        assert_eq!(
            Pal::new(true, parse_hex("#A238FF").unwrap()).on_accent,
            Color::WHITE
        );
        assert_ne!(
            Pal::new(true, parse_hex("#EAB308").unwrap()).on_accent,
            Color::WHITE
        );
    }
}
