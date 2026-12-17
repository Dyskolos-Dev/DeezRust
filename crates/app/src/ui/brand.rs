//! The DeezRust logo: icon variants, the wordmark and the window icon.
//!
//! The artwork lives in `assets/brand/` (SVG) and `assets/brand/generated/` (PNG, made by
//! `cargo run -p deezrust --example gen_brand`); both are embedded in the exe.
use crate::app::Message;
use crate::ui::theme::{size, Pal, BOLD};
use crate::ui::widgets::buttons::link;
use crate::ui::widgets::icons::{solid, Solid};
pub use dz_core::settings::AppIcon;
use iced::widget::image::Handle as FlowArt;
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

/// Flow's name, as its cover writes it (a brand name: it is not translated).
pub const FLOW: &str = "Flow";

/// A PNG of the brand, decoded (once: callers keep the handle, so the GPU gets it once too).
/// Decoded here rather than by the renderer, which would show nothing on its first frames.
fn decoded(png: &'static [u8]) -> FlowArt {
    match image::load_from_memory_with_format(png, image::ImageFormat::Png) {
        Ok(picture) => {
            let rgba = picture.into_rgba8();
            let (width, height) = rgba.dimensions();
            FlowArt::from_rgba(width, height, rgba.into_raw())
        }
        // Ruled out by a test.
        Err(_) => FlowArt::from_bytes(png),
    }
}

/// Flow's cover, as `gen_brand` draws it.
mod flow_png {
    pub const SMALL: &[u8] =
        include_bytes!("../../../../assets/brand/generated/flow-small-128.png");
    pub const BASE: &[u8] = include_bytes!("../../../../assets/brand/generated/flow-base.png");
    pub const WAVES: &[u8] = include_bytes!("../../../../assets/brand/generated/flow-waves.png");
}

/// Up to this side, Flow's cover is the bold drawing, without its name.
const FLOW_SMALL: f32 = 72.0;
/// The layers' pixels per unit of the cover (a cover is 100 units, 512 px).
const FLOW_SCALE: f32 = 5.12;
/// Pixels per unit across the strip of waves, squeezed to fit the GPU atlas (see `gen_brand`).
const FLOW_STRIP_SCALE: f32 = 3.4;
/// The waves repeat every this many units (see `gen_brand`).
const FLOW_PERIOD: f32 = 200.0;
/// How fast the waves drift while Flow plays, in units a second: a whole period in a little over
/// a minute, slow enough to be felt rather than watched.
const FLOW_SPEED: f32 = 3.0;

/// How far the waves have drifted after `drift` seconds of Flow playing, plus `elapsed` more;
/// it loops, so it never grows.
pub fn flow_drift(drift: f32, elapsed: f32) -> f32 {
    (drift + elapsed) % (FLOW_PERIOD / FLOW_SPEED)
}

/// Flow's cover, `side` pixels square with corners of `radius`, its waves `drift` seconds along
/// (see [`flow_drift`]; 0 when it has not played): a warm gradient crossed by silky ribbons,
/// with "Flow" written on it once there is room to read it. Small, it is a bolder drawing that
/// stays still.
pub fn flow_cover<'a>(side: f32, radius: f32, drift: f32) -> Element<'a, Message> {
    use iced::widget::image;
    use std::sync::LazyLock;
    static SMALL: LazyLock<FlowArt> = LazyLock::new(|| decoded(flow_png::SMALL));
    static BASE: LazyLock<FlowArt> = LazyLock::new(|| decoded(flow_png::BASE));
    static WAVES: LazyLock<FlowArt> = LazyLock::new(|| decoded(flow_png::WAVES));

    let layer = |handle: &FlowArt| {
        image(handle.clone())
            .width(side)
            .height(side)
            .content_fit(iced::ContentFit::Cover)
            .border_radius(radius)
    };
    if side <= FLOW_SMALL {
        return layer(&SMALL).into();
    }
    // A window a square wide on the strip of waves, `drift` along it, stretched back to square.
    let along = (flow_drift(drift, 0.0) * FLOW_SPEED * FLOW_STRIP_SCALE) as u32;
    let waves = layer(&WAVES)
        .crop(iced::Rectangle {
            x: along,
            y: 0,
            width: (100.0 * FLOW_STRIP_SCALE) as u32,
            height: (100.0 * FLOW_SCALE) as u32,
        })
        .content_fit(iced::ContentFit::Fill);
    let name = container(
        text(FLOW)
            .size(side * 0.2)
            .font(BOLD)
            .color(Color::WHITE)
            .wrapping(text::Wrapping::None),
    )
    .width(side)
    .height(side)
    .align_x(Alignment::Start)
    .align_y(Alignment::End)
    .padding([side * 0.055, side * 0.085]);
    iced::widget::stack![layer(&BASE), waves, name].into()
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
    fn flow_cover_layers_decode_and_the_waves_loop() {
        let png = |bytes| {
            image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                .unwrap()
                .into_rgba8()
        };
        let square = (100.0 * FLOW_SCALE) as u32;
        assert_eq!(png(flow_png::SMALL).dimensions(), (128, 128));
        assert_eq!(png(flow_png::BASE).dimensions(), (square, square));
        let waves = png(flow_png::WAVES);
        let period = (FLOW_PERIOD * FLOW_STRIP_SCALE) as u32;
        let window = (100.0 * FLOW_STRIP_SCALE) as u32;
        // A square past one period, so every window the drift opens is inside the strip; and no
        // wider than the GPU atlas takes.
        assert_eq!(waves.dimensions(), (period + window, square));
        assert!(waves.width() <= 1024);
        let along = |seconds| (flow_drift(seconds, 0.0) * FLOW_SPEED * FLOW_STRIP_SCALE) as u32;
        assert!(along(1.0e6) + window <= waves.width());
        // The strip repeats: the window one period along is the same as the first, so the loop
        // has no seam (rounding apart).
        // Premultiplied: the colour of a nearly clear pixel means little.
        let premultiplied = |x, y| {
            let [r, g, b, a] = waves.get_pixel(x, y).0;
            [r, g, b]
                .map(|c| u32::from(c) * u32::from(a) / 255)
                .into_iter()
                .chain([u32::from(a)])
        };
        let mut worst = (0, 0, 0);
        for y in (0..square).step_by(3) {
            for x in (0..window).step_by(3) {
                for (a, b) in premultiplied(x, y).zip(premultiplied(x + period, y)) {
                    if a.abs_diff(b) > worst.0 {
                        worst = (a.abs_diff(b), x, y);
                    }
                }
            }
        }
        assert!(worst.0 <= 4, "seam: {worst:?}");
        // And there are waves on it.
        assert!(waves.pixels().filter(|p| p.0[3] > 40).count() > (window * square / 20) as usize);
    }

    #[test]
    fn flow_drift_loops() {
        let lap = FLOW_PERIOD / FLOW_SPEED;
        assert!((flow_drift(lap - 1.0, 2.0) - 1.0).abs() < 1e-3);
        assert_eq!(flow_drift(0.0, 0.0), 0.0);
    }

    #[test]
    fn rouille_is_the_default_accent() {
        assert_eq!(
            crate::ui::theme::to_hex(ROUILLE),
            dz_core::Settings::default().appearance.accent
        );
    }
}
