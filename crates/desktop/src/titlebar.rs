//! The title bar of the main window: in the colours of the app's theme, or with a material of
//! Windows 11 (Mica, Acrylic) behind it.
//!
//! The window's content stays opaque (the renderer cannot draw a see-through window on
//! Windows), so the material shows in the title bar only.
//!
//! Each Windows does what it can: Windows 11 22H2 (build 22621) and later do it all, Windows 11
//! 21H2 does the colours but no material, Windows 10 only the dark mode. [`apply`] says what was
//! refused. On other platforms it does nothing.

/// An opaque colour, red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// What fills the title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Material {
    /// The colours of [`TitleBar::caption`] and [`TitleBar::text`].
    #[default]
    None,
    Mica,
    Acrylic,
}

/// How the title bar should look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleBar {
    /// Light caption buttons on a dark frame; also tints the material.
    pub dark: bool,
    pub material: Material,
    /// The background of the caption, without a material.
    pub caption: Rgb,
    /// The title, without a material.
    pub text: Rgb,
}

/// What Windows accepted of a [`TitleBar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    /// The caption and title colours.
    pub colours: bool,
    /// The material (also tried when it is [`Material::None`], to learn whether there could be
    /// one).
    pub material: bool,
}

/// `COLORREF`: 0x00BBGGRR.
#[cfg_attr(not(windows), allow(dead_code))]
fn colorref(Rgb(r, g, b): Rgb) -> u32 {
    u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16
}

pub use imp::apply;

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_TRANSIENTWINDOW,
        DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
    };

    /// Sets one attribute of 4 bytes; false when Windows refuses it.
    fn set<T: Copy>(hwnd: isize, attribute: DWMWINDOWATTRIBUTE, value: T) -> bool {
        const { assert!(std::mem::size_of::<T>() == 4) };
        // SAFETY: `value` lives across the call and is the 4 bytes the attribute expects; a
        // window that is gone only makes the call fail.
        let result = unsafe {
            DwmSetWindowAttribute(
                hwnd as _,
                attribute as u32,
                std::ptr::from_ref(&value).cast(),
                std::mem::size_of::<T>() as u32,
            )
        };
        result >= 0
    }

    /// Styles the title bar of window `hwnd` (its raw `HWND`).
    pub fn apply(hwnd: isize, bar: TitleBar) -> Applied {
        set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(bar.dark));
        let backdrop = match bar.material {
            Material::None => DWMSBT_AUTO,
            Material::Mica => DWMSBT_MAINWINDOW,
            Material::Acrylic => DWMSBT_TRANSIENTWINDOW,
        };
        let material = set(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, backdrop);
        // A coloured caption would hide the material.
        let plain = bar.material == Material::None || !material;
        let (caption, text) = if plain {
            (colorref(bar.caption), colorref(bar.text))
        } else {
            (DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT)
        };
        let colours = set(hwnd, DWMWA_CAPTION_COLOR, caption) && set(hwnd, DWMWA_TEXT_COLOR, text);
        Applied { colours, material }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    /// No title bar of ours to style here.
    pub fn apply(_hwnd: isize, _bar: TitleBar) -> Applied {
        Applied {
            colours: false,
            material: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_in_windows_order() {
        assert_eq!(colorref(Rgb(0x12, 0x34, 0x56)), 0x0056_3412);
        assert_eq!(colorref(Rgb(0, 0, 0)), 0);
    }

    #[test]
    fn a_window_that_does_not_exist_is_refused_quietly() {
        let bar = TitleBar {
            dark: true,
            material: Material::Mica,
            caption: Rgb(0, 0, 0),
            text: Rgb(255, 255, 255),
        };
        let applied = apply(0, bar);
        assert!(!applied.colours && !applied.material);
    }
}
