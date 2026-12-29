//! Design tokens: the palette of the chosen preset with its accent, spacing, radii and type
//! scale. The presets themselves are data, in [`crate::ui::palette`].
use crate::ui::palette::{self, Preset};
use iced::font::Weight;
use iced::theme::Palette;
use iced::{Color, Font, Theme};

/// Every colour of the UI: a [`Preset`] with its accent. `Copy`, so style closures can capture it
/// by value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pal {
    pub dark: bool,
    /// The window: sidebar, player bar, title bar.
    pub bg: Color,
    /// Main content panels.
    pub surface: Color,
    /// Cards, inputs, rails.
    pub card: Color,
    /// Dialogs, toasts, pick lists.
    pub elevated: Color,
    /// Context menus.
    pub menu: Color,
    pub hover: Color,
    pub pressed: Color,
    pub border: Color,
    /// The edge of floating surfaces.
    pub edge: Color,
    /// The outline of content panels (transparent unless they would melt into the window).
    pub panel_edge: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    /// Fills, icons and marks: readable at 3:1 on every surface.
    pub accent: Color,
    pub accent_hover: Color,
    /// The accent for text: readable at 4.5:1 on every surface.
    pub accent_text: Color,
    /// Text on top of the accent.
    pub on_accent: Color,
    pub danger: Color,
    pub success: Color,
    pub warning: Color,
    /// Shadows and scrims.
    pub shade: Color,
    /// Light laid over artwork.
    pub glass: Color,
    /// The knob of a switch.
    pub knob: Color,
    /// The preset these colours come from, and the accent as chosen: what [`Pal::stage`] needs.
    preset: &'static Preset,
    chosen: Color,
}

impl Pal {
    pub fn new(preset: &'static Preset, accent: Color) -> Self {
        let p = preset;
        let grounds = [p.bg, p.surface, p.card];
        let fill = legible(accent, &grounds, p.text, 3.0);
        Pal {
            dark: p.dark,
            bg: p.bg,
            surface: p.surface,
            card: p.card,
            elevated: p.elevated,
            menu: p.menu,
            hover: p.hover,
            pressed: p.pressed,
            border: p.border,
            edge: p.edge,
            panel_edge: p.panel_edge,
            text: p.text,
            muted: p.muted,
            faint: p.faint,
            accent: fill,
            accent_hover: if p.dark {
                mix(fill, Color::WHITE, 0.14)
            } else {
                mix(fill, Color::BLACK, 0.10)
            },
            accent_text: legible(accent, &grounds, p.text, 4.5),
            on_accent: on_color(fill),
            danger: p.danger,
            success: p.success,
            warning: p.warning,
            shade: p.shade,
            glass: p.glass,
            knob: p.knob,
            preset,
            chosen: accent,
        }
    }

    /// The iced theme for these colours (used by widgets we do not style ourselves).
    pub fn theme(&self) -> Theme {
        Theme::custom(
            self.preset.name,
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

    /// The colours of the full-screen player, always dark over its artwork: these ones, or
    /// Sombre's when they are light.
    pub fn stage(&self) -> Self {
        if self.dark {
            *self
        } else {
            Pal::new(&palette::DARK, self.chosen)
        }
    }

    /// Every colour passed through `f`.
    fn map(self, f: impl Fn(Color) -> Color) -> Self {
        Pal {
            bg: f(self.bg),
            surface: f(self.surface),
            card: f(self.card),
            elevated: f(self.elevated),
            menu: f(self.menu),
            hover: f(self.hover),
            pressed: f(self.pressed),
            border: f(self.border),
            edge: f(self.edge),
            panel_edge: f(self.panel_edge),
            text: f(self.text),
            muted: f(self.muted),
            faint: f(self.faint),
            accent: f(self.accent),
            accent_hover: f(self.accent_hover),
            accent_text: f(self.accent_text),
            on_accent: f(self.on_accent),
            danger: f(self.danger),
            success: f(self.success),
            warning: f(self.warning),
            shade: f(self.shade),
            glass: f(self.glass),
            knob: f(self.knob),
            ..self
        }
    }

    /// The same colours seen through `opacity` (0 to 1): a view fading in or out.
    pub fn faded(self, opacity: f32) -> Self {
        self.map(|c| Color {
            a: c.a * opacity,
            ..c
        })
    }

    /// A colour derived from artwork, toned for a header gradient on this theme.
    pub fn tint(&self, color: Color) -> Color {
        if self.dark {
            mix(color, self.shade, 0.35)
        } else {
            mix(color, self.surface, 0.45)
        }
    }
}

/// `color`, moved toward `toward` until it reads at `ratio` on each of `grounds`.
fn legible(color: Color, grounds: &[Color], toward: Color, ratio: f32) -> Color {
    let reads = |c: Color| grounds.iter().all(|g| contrast(c, *g) >= ratio);
    (0..=20)
        .map(|step| mix(color, toward, step as f32 / 20.0))
        .find(|c| reads(*c))
        .unwrap_or(toward)
}

/// The text colour for a fill of `color`: white, or near black on light colours.
pub fn on_color(color: Color) -> Color {
    if luminance(color) > 0.55 {
        rgb(0x10, 0x0E, 0x14)
    } else {
        Color::WHITE
    }
}

/// Text and marks over artwork and coloured tiles, which look the same in every theme.
pub const ON_MEDIA: Color = Color::WHITE;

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

/// WCAG contrast ratio of two opaque colours, from 1 (the same) to 21 (black on white).
pub fn contrast(a: Color, b: Color) -> f32 {
    let linear = |c: f32| {
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let l = |c: Color| 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    let (x, y) = (l(a), l(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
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

#[cfg(windows)]
pub const FONT: Font = Font::with_name("Segoe UI");
#[cfg(not(windows))]
pub const FONT: Font = Font::with_name("Inter");

/// The files of [`FONT`], in every weight below; Windows has its own.
#[cfg(windows)]
pub const FONTS: &[&[u8]] = &[];
#[cfg(not(windows))]
pub const FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../../assets/fonts/Inter-Black.ttf"),
];

/// What iced draws with: the text's font and the icons'.
pub fn settings() -> iced::Settings {
    let fonts = FONTS.iter().chain([&lucide_icons::LUCIDE_FONT_BYTES]);
    iced::Settings {
        fonts: fonts.map(|font| (*font).into()).collect(),
        default_font: FONT,
        ..iced::Settings::default()
    }
}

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

    /// A weight without a file of its own would be drawn as its nearest neighbour.
    #[cfg(not(windows))]
    #[test]
    fn every_weight_has_its_font() {
        use iced::advanced::graphics::text::cosmic_text::{fontdb, Weight as W};
        let mut db = fontdb::Database::new();
        for font in FONTS {
            db.load_font_data(font.to_vec());
        }
        let faces = db.faces().map(|f| (f.families[0].0.clone(), f.weight));
        let mut faces: Vec<_> = faces.collect();
        faces.sort_by_key(|(_, weight)| *weight);
        let inter = |weight| ("Inter".to_owned(), weight);
        let wanted = [W::NORMAL, W::SEMIBOLD, W::BOLD, W::BLACK].map(inter);
        assert_eq!(faces, wanted);
        let used = [FONT, SEMIBOLD, BOLD, BLACK].map(|f| f.weight);
        let weights = [
            Weight::Normal,
            Weight::Semibold,
            Weight::Bold,
            Weight::Black,
        ];
        assert_eq!(used, weights);
    }

    #[test]
    fn contrast_is_the_wcag_ratio() {
        let close = |a: f32, b: f32| (a - b).abs() < 0.05;
        assert!(close(contrast(Color::BLACK, Color::WHITE), 21.0));
        assert!(close(contrast(Color::WHITE, Color::BLACK), 21.0));
        assert!(close(contrast(DEFAULT_ACCENT, DEFAULT_ACCENT), 1.0));
        // #767676 is the lightest grey readable on white at 4.5:1.
        assert!(close(contrast(rgb(0x76, 0x76, 0x76), Color::WHITE), 4.54));
    }

    #[test]
    fn text_on_accent_is_readable() {
        let dark = |hex| Pal::new(&palette::DARK, parse_hex(hex).unwrap());
        assert_eq!(dark("#A238FF").on_accent, Color::WHITE);
        assert_ne!(dark("#EAB308").on_accent, Color::WHITE);
    }

    /// Text, secondary text and status colours read at 4.5:1 or more on every surface of every
    /// preset; tertiary text at 3:1.
    #[test]
    fn every_preset_is_readable() {
        for preset in palette::ALL {
            let p = Pal::new(preset, DEFAULT_ACCENT);
            let grounds = [p.bg, p.surface, p.card, p.elevated, p.menu];
            for (ground, name) in grounds
                .iter()
                .zip(["bg", "surface", "card", "elevated", "menu"])
            {
                let at = |color: Color, ratio: f32, what: &str| {
                    let c = contrast(color, *ground);
                    assert!(c >= ratio, "{}: {what} on {name} is {c:.2}", preset.name);
                };
                at(p.text, 7.0, "text");
                at(p.muted, 4.5, "muted");
                at(p.faint, 3.0, "faint");
                at(p.danger, 4.5, "danger");
                at(p.success, 4.5, "success");
                at(p.warning, 4.5, "warning");
            }
        }
    }

    /// Whatever accent is chosen, it reads on every preset: as a mark at 3:1, as text at 4.5:1.
    #[test]
    fn every_accent_reads_on_every_preset() {
        let custom = ["#123456", "#FFFFFF", "#000000", "#777777"];
        for preset in palette::ALL {
            for hex in ACCENTS.iter().chain(&custom) {
                let p = Pal::new(preset, parse_hex(hex).unwrap());
                for ground in [p.bg, p.surface, p.card] {
                    assert!(
                        contrast(p.accent, ground) >= 3.0,
                        "{hex} on {}",
                        preset.name
                    );
                    assert!(
                        contrast(p.accent_text, ground) >= 4.5,
                        "{hex} on {}",
                        preset.name
                    );
                }
            }
        }
        // An accent that already reads is left as chosen.
        assert_eq!(
            Pal::new(&palette::DARK, DEFAULT_ACCENT).accent,
            DEFAULT_ACCENT
        );
    }

    #[test]
    fn presets_are_distinct_designs() {
        for (i, a) in palette::ALL.iter().enumerate() {
            for b in &palette::ALL[i + 1..] {
                assert_ne!((a.bg, a.surface, a.card), (b.bg, b.surface, b.card));
                assert_ne!(a.name, b.name);
            }
        }
        assert_eq!(palette::OLED.bg, Color::BLACK);
        assert_eq!(palette::OLED.surface, Color::BLACK);
    }

    #[test]
    fn the_full_screen_player_stays_dark() {
        let light = Pal::new(&palette::LIGHT, DEFAULT_ACCENT);
        assert!(light.stage().dark);
        let midnight = Pal::new(&palette::MIDNIGHT, DEFAULT_ACCENT);
        assert_eq!(midnight.stage(), midnight);
    }
}
