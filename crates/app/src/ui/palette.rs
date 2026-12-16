//! The theme presets, as data: every colour of the UI but the accent, which
//! [`crate::ui::theme::Pal`] adds on top.
//!
//! Each preset is designed whole, from the window background up to the menus, and keeps text
//! readable on all of its surfaces (see the tests of [`crate::ui::theme`]).
use dz_core::settings::ThemePreset;
use iced::Color;

/// The colours of one preset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    /// Its name for iced's theme.
    pub name: &'static str,
    pub dark: bool,
    /// The window: sidebar, player bar, title bar.
    pub bg: Color,
    /// The content panels.
    pub surface: Color,
    /// Cards, inputs, rails, settings groups.
    pub card: Color,
    /// Dialogs, toasts, pick lists.
    pub elevated: Color,
    /// Context menus, one step above `elevated`.
    pub menu: Color,
    /// Laid over any surface under the mouse, and while pressed.
    pub hover: Color,
    pub pressed: Color,
    /// Hairlines and outlines.
    pub border: Color,
    /// The edge of what floats (menus).
    pub edge: Color,
    /// The outline of the content panels, where they would melt into the window.
    pub panel_edge: Color,
    /// Text: primary, secondary, and tertiary (placeholders, disabled, small headings).
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub danger: Color,
    pub success: Color,
    pub warning: Color,
    /// Shadows, scrims, the dim behind dialogs.
    pub shade: Color,
    /// Light laid over artwork (the full-screen player's panels).
    pub glass: Color,
    /// The knob of a switch.
    pub knob: Color,
}

/// `0xRRGGBB`.
const fn hex(rgb: u32) -> Color {
    Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// `0xRRGGBB` at opacity `a`.
const fn hexa(rgb: u32, a: f32) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, a)
}

const WHITE: u32 = 0xFFFFFF;
const BLACK: u32 = 0x000000;

/// "Sombre": the original look, a violet-tinted near black.
pub const DARK: Preset = Preset {
    name: "DeezRust Sombre",
    dark: true,
    bg: hex(0x0B0A0F),
    surface: hex(0x15131A),
    card: hex(0x1E1B24),
    elevated: hex(0x27242F),
    menu: hex(0x2D2A35),
    hover: hexa(WHITE, 0.06),
    pressed: hexa(WHITE, 0.11),
    border: hexa(WHITE, 0.08),
    edge: hexa(WHITE, 0.14),
    panel_edge: hexa(WHITE, 0.0),
    text: hex(0xF4F2F7),
    muted: hex(0xA9A4B5),
    faint: hex(0x7D788B),
    danger: hex(0xF26B79),
    success: hex(0x3DD68C),
    warning: hex(0xF5B74A),
    shade: hex(BLACK),
    glass: hex(WHITE),
    knob: hex(WHITE),
};

/// Pure black where the screen is lit least, for OLED screens; neutral greys above it. The
/// panels, black on black, get a hairline instead.
pub const OLED: Preset = Preset {
    name: "DeezRust OLED",
    dark: true,
    bg: hex(BLACK),
    surface: hex(BLACK),
    card: hex(0x0E0E10),
    elevated: hex(0x18181B),
    menu: hex(0x202024),
    hover: hexa(WHITE, 0.07),
    pressed: hexa(WHITE, 0.12),
    border: hexa(WHITE, 0.09),
    edge: hexa(WHITE, 0.16),
    panel_edge: hexa(WHITE, 0.07),
    text: hex(0xF5F5F7),
    muted: hex(0xA8A8B0),
    faint: hex(0x7A7A84),
    danger: hex(0xF25C6B),
    success: hex(0x3DD68C),
    warning: hex(0xF5B74A),
    shade: hex(BLACK),
    glass: hex(WHITE),
    knob: hex(WHITE),
};

/// "Clair": white panels on a soft lilac-grey window.
pub const LIGHT: Preset = Preset {
    name: "DeezRust Clair",
    dark: false,
    bg: hex(0xEEECF3),
    surface: hex(WHITE),
    card: hex(0xF5F3F9),
    elevated: hex(WHITE),
    menu: hex(WHITE),
    hover: hexa(BLACK, 0.05),
    pressed: hexa(BLACK, 0.09),
    border: hexa(BLACK, 0.09),
    edge: hexa(BLACK, 0.12),
    panel_edge: hexa(BLACK, 0.0),
    text: hex(0x17151D),
    muted: hex(0x5D5969),
    faint: hex(0x7E7A8B),
    danger: hex(0xC8283D),
    success: hex(0x0C7343),
    warning: hex(0x8C5800),
    shade: hex(BLACK),
    glass: hex(WHITE),
    knob: hex(WHITE),
};

/// "Rouille": a warm dark, browns tinted with the logo's colour.
pub const ROUILLE: Preset = Preset {
    name: "DeezRust Rouille",
    dark: true,
    bg: hex(0x140C0A),
    surface: hex(0x1E1411),
    card: hex(0x291C18),
    elevated: hex(0x34251F),
    menu: hex(0x3B2A24),
    hover: hexa(0xFFE2D6, 0.07),
    pressed: hexa(0xFFE2D6, 0.12),
    border: hexa(0xFFD9CA, 0.09),
    edge: hexa(0xFFD9CA, 0.15),
    panel_edge: hexa(WHITE, 0.0),
    text: hex(0xFBF1EC),
    muted: hex(0xC4AA9F),
    faint: hex(0x947A70),
    danger: hex(0xF26A7A),
    success: hex(0x4CD493),
    warning: hex(0xF5BE5A),
    shade: hex(0x070302),
    glass: hex(0xFFF1EA),
    knob: hex(0xFFF8F4),
};

/// "Minuit": deep navy blues.
pub const MIDNIGHT: Preset = Preset {
    name: "DeezRust Minuit",
    dark: true,
    bg: hex(0x070B16),
    surface: hex(0x0D1324),
    card: hex(0x141B31),
    elevated: hex(0x1C2540),
    menu: hex(0x232D4B),
    hover: hexa(0xD6E2FF, 0.07),
    pressed: hexa(0xD6E2FF, 0.12),
    border: hexa(0xCAD8FF, 0.09),
    edge: hexa(0xCAD8FF, 0.16),
    panel_edge: hexa(WHITE, 0.0),
    text: hex(0xEEF2FB),
    muted: hex(0x9EA9C6),
    faint: hex(0x6F7BA0),
    danger: hex(0xF4707F),
    success: hex(0x45D69A),
    warning: hex(0xF5BC55),
    shade: hex(0x01030A),
    glass: hex(0xEDF2FF),
    knob: hex(0xF7F9FF),
};

/// The colours of `theme`; [`ThemePreset::System`] is Sombre or Clair as Windows is.
pub fn preset(theme: ThemePreset, system_dark: bool) -> &'static Preset {
    match theme {
        ThemePreset::Dark => &DARK,
        ThemePreset::Oled => &OLED,
        ThemePreset::Light => &LIGHT,
        ThemePreset::Rouille => &ROUILLE,
        ThemePreset::Midnight => &MIDNIGHT,
        ThemePreset::System if system_dark => &DARK,
        ThemePreset::System => &LIGHT,
    }
}

/// Every preset, once.
#[cfg(test)]
pub const ALL: [&Preset; 5] = [&DARK, &OLED, &LIGHT, &ROUILLE, &MIDNIGHT];
