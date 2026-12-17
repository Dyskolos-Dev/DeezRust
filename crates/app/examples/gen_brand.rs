//! Regenerates the raster brand assets from the SVGs in `assets/brand/`:
//!
//! ```text
//! cargo run -p deezrust --example gen_brand
//! ```
//!
//! Writes, in `assets/brand/generated/`:
//! - `icon-<size>.png` (Signature) and `icon-<variant>-<size>.png` (`dark`, `light`, `tinted`)
//!   for 16, 20, 24, 32, 40, 48, 64, 128, 256 and 512 px;
//! - `deezrust.ico` (Signature; 16, 20, 24, 32, 40, 48, 64 and 256 px), embedded in the exe by
//!   `build.rs` and used by the installer;
//! - Flow's cover: `flow-base.png` and `flow-waves.png` (its layers: see `flow` below),
//!   `flow-small-128.png` (a bolder drawing, for 40 to 64 px) and `flow-512.png` (the whole
//!   cover, for reference; its vector goes to `assets/brand/flow.svg`).
//!
//! The output is committed, so neither CI nor the installer need to run this. Each size is
//! rendered from the vector, not scaled down from a bigger bitmap. Needs no external program.

use std::path::{Path, PathBuf};

use resvg::{tiny_skia, usvg};

/// (file stem of the SVG, suffix of the PNG names).
const VARIANTS: [(&str, &str); 4] = [
    ("icon", "icon"),
    ("icon-dark", "icon-dark"),
    ("icon-light", "icon-light"),
    ("icon-tinted", "icon-tinted"),
];
const PNG_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 128, 256, 512];
const ICO_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

/// Optical hinting: at small sizes the 7-unit strokes of the glyph fall to about one pixel and
/// blur, so they are drawn bolder (with the dot in proportion). 40 px and above are untouched.
fn hinted(svg: &str, size: u32) -> String {
    let stroke = match size {
        0..=20 => 10.0,
        21..=32 => 8.5,
        _ => return svg.to_owned(),
    };
    svg.replace("stroke-width=\"7\"", &format!("stroke-width=\"{stroke}\""))
        .replace("r=\"4.5\"", &format!("r=\"{}\"", 4.5 * stroke / 7.0))
}

fn render(svg: &str, size: u32) -> tiny_skia::Pixmap {
    let svg = hinted(svg, size);
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).expect("valid SVG");
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("non-empty pixmap");
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
}

/// Straight (non-premultiplied) RGBA8.
fn rgba(pixmap: &tiny_skia::Pixmap) -> Vec<u8> {
    pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/brand");
    let out: PathBuf = root.join("generated");
    std::fs::create_dir_all(&out).expect("create generated/");

    for (stem, name) in VARIANTS {
        let svg = std::fs::read_to_string(root.join(format!("{stem}.svg"))).expect("read SVG");
        for size in PNG_SIZES {
            let file = if name == "icon" {
                format!("icon-{size}.png")
            } else {
                format!("{name}-{size}.png")
            };
            render(&svg, size)
                .save_png(out.join(&file))
                .expect("write PNG");
        }
        if stem == "icon" {
            let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
            for size in ICO_SIZES {
                let image = ico::IconImage::from_rgba_data(size, size, rgba(&render(&svg, size)));
                dir.add_entry(ico::IconDirEntry::encode(&image).expect("encode ICO frame"));
            }
            let file = std::fs::File::create(out.join("deezrust.ico")).expect("create ICO");
            dir.write(file).expect("write ICO");
        }
    }
    flow(&root, &out);
    println!("wrote {}", out.display());
}

// ---- Flow ----
//
// Flow's cover: a warm gradient (Rouille, magenta, violet, night) crossed by silky ribbons, the
// endless music. Drawn here rather than by hand, the curves being sines. The app writes "Flow" on
// it itself, in its own bold (resvg has no fonts here), and only where it is big enough to read.
//
// It comes in layers, so the app can let the waves drift while Flow plays: the still background
// (`flow-base.png`) and the waves alone on a strip three squares wide (`flow-waves.png`) that
// repeats every two squares, of which the app shows a square-wide window. Every wave and every
// gradient along them has a period that divides [`PERIOD`].

/// The waves repeat every `PERIOD` units (a square is 100).
const PERIOD: f32 = 200.0;
/// The strip of waves: a square past one period, so any window of a square fits in it.
const STRIP: f32 = PERIOD + 100.0;
/// Pixels per unit across the strip of waves. It is squeezed (it stays 512 px high, 5.12 px a
/// unit): the GPU atlas takes pictures up to 1024 px wide, and the waves, nearly level, keep
/// their sharpness up and down. The app stretches its window back to a square.
const STRIP_SCALE: f32 = 3.4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlowDetail {
    /// Fine silk lines over soft bands, for cards and headers.
    Full,
    /// Fewer, bolder bands, for 40 to 64 px (player bar, rows).
    Small,
}

fn flow(root: &Path, out: &Path) {
    let whole = |detail| {
        let mut svg = svg_open(100.0, 512);
        svg.push_str(&flow_background(detail));
        svg.push_str(&flow_waves(detail, 100.0));
        svg.push_str("</svg>\n");
        svg
    };
    // The whole cover, still: the small drawing, and the reference picture of the full one.
    render(&whole(FlowDetail::Small), 128)
        .save_png(out.join("flow-small-128.png"))
        .expect("write PNG");
    let full = whole(FlowDetail::Full);
    render(&full, 512)
        .save_png(out.join("flow-512.png"))
        .expect("write PNG");
    std::fs::write(root.join("flow.svg"), &full).expect("write flow.svg");

    // The layers.
    let mut base = svg_open(100.0, 512);
    base.push_str(&flow_background(FlowDetail::Full));
    base.push_str("</svg>\n");
    render(&base, 512)
        .save_png(out.join("flow-base.png"))
        .expect("write PNG");
    let strip_width = (STRIP * STRIP_SCALE).round() as u32;
    let mut waves = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{strip_width}" height="512" viewBox="0 0 {STRIP} 100" preserveAspectRatio="none">
"#
    );
    waves.push_str(&flow_waves(FlowDetail::Full, STRIP));
    waves.push_str("</svg>\n");
    // The SVG says its size in pixels: drawn as it is.
    let tree = usvg::Tree::from_str(&waves, &usvg::Options::default()).expect("valid SVG");
    let mut strip = tiny_skia::Pixmap::new(strip_width, 512).expect("pixmap");
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut strip.as_mut());
    strip
        .save_png(out.join("flow-waves.png"))
        .expect("write PNG");
}

/// An SVG `width` units wide and 100 high, `pixels` high when shown.
fn svg_open(width: f32, pixels: u32) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{pixels}" viewBox="0 0 {width} 100">
"#,
        (width / 100.0 * pixels as f32) as u32
    )
}

/// Points along `f` from x = -5 to `width` + 5 (a little past the edges, which are clipped),
/// every half unit: the same points one period along, so the strip repeats exactly.
fn curve(width: f32, f: impl Fn(f32) -> f32) -> Vec<(f32, f32)> {
    let steps = ((width + 10.0) * 2.0) as usize;
    (0..=steps)
        .map(|i| {
            let x = -5.0 + i as f32 * 0.5;
            (x, f(x))
        })
        .collect()
}

fn polyline(points: &[(f32, f32)]) -> String {
    let mut d = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        d.push_str(if i == 0 { "M" } else { "L" });
        d.push_str(&format!("{x:.2} {y:.2} "));
    }
    d
}

/// A band between two curves, closed.
fn band(top: &[(f32, f32)], bottom: &[(f32, f32)]) -> String {
    let mut d = polyline(top);
    for (x, y) in bottom.iter().rev() {
        d.push_str(&format!("L{x:.2} {y:.2} "));
    }
    d.push('Z');
    d
}

const TAU: f32 = std::f32::consts::TAU;

/// A flowing ribbon: a centre line `y0 + amp·sin`, swelling and thinning along the way.
/// Frequencies are in waves per square, multiples of 100 / [`PERIOD`].
struct Ribbon {
    y0: f32,
    amp: f32,
    freq: f32,
    phase: f32,
    /// Half its thickness at the widest.
    half: f32,
    /// How the thickness breathes along it.
    swell_freq: f32,
    swell_phase: f32,
}

impl Ribbon {
    fn centre(&self, x: f32) -> f32 {
        self.y0 + self.amp * (TAU * self.freq * x / 100.0 + self.phase).sin()
    }

    fn half_at(&self, x: f32) -> f32 {
        let s = 0.5 + 0.5 * (TAU * self.swell_freq * x / 100.0 + self.swell_phase).sin();
        self.half * (0.18 + 0.82 * s)
    }

    /// The line at `t` across it, from -1 (one edge) to 1 (the other); the lines twist as the
    /// width breathes, like a silk ribbon turning.
    fn strand(&self, width: f32, t: f32) -> Vec<(f32, f32)> {
        curve(width, |x| self.centre(x) + t * self.half_at(x))
    }

    fn outline(&self, width: f32) -> String {
        band(&self.strand(width, -1.0), &self.strand(width, 1.0))
    }
}

/// The glyph of the logo (from `glyph-mono.svg`), white, `side` units high at (`x`, `y`).
fn flow_glyph(x: f32, y: f32, side: f32, opacity: f32) -> String {
    // The glyph's own box is (24, 21) 45 x 58.
    let s = side / 58.0;
    format!(
        r##"<g opacity="{opacity}" transform="translate({x} {y}) scale({s}) translate(-24 -21)"><g fill="none" stroke="#FFFFFF" stroke-width="7" stroke-linecap="round"><line x1="28" y1="25" x2="28" y2="75"/><path d="M40 25 A25 25 0 0 1 40 75"/><path d="M40 37 A13 13 0 0 1 40 63"/></g><circle cx="40" cy="50" r="4.5" fill="#FFFFFF"/></g>
"##
    )
}

/// The still part: the gradient, its glows, the shade at the bottom (for the name) and the
/// glyph.
fn flow_background(detail: FlowDetail) -> String {
    let mut svg = String::from(
        r##"<defs>
  <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="#FF8A3D"/>
    <stop offset="0.2" stop-color="#FF4F1F"/>
    <stop offset="0.48" stop-color="#E0245E"/>
    <stop offset="0.74" stop-color="#6B21A8"/>
    <stop offset="1" stop-color="#140A26"/>
  </linearGradient>
  <radialGradient id="glow" cx="0.18" cy="0.12" r="0.65">
    <stop offset="0" stop-color="#FFC27A" stop-opacity="0.6"/>
    <stop offset="1" stop-color="#FFC27A" stop-opacity="0"/>
  </radialGradient>
  <radialGradient id="bloom" cx="0.9" cy="0.35" r="0.55">
    <stop offset="0" stop-color="#FF3D8B" stop-opacity="0.45"/>
    <stop offset="1" stop-color="#FF3D8B" stop-opacity="0"/>
  </radialGradient>
  <linearGradient id="floor" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0.55" stop-color="#0E0E10" stop-opacity="0"/>
    <stop offset="1" stop-color="#0E0E10" stop-opacity="0.55"/>
  </linearGradient>
</defs>
<rect width="100" height="100" fill="url(#bg)"/>
<rect width="100" height="100" fill="url(#glow)"/>
<rect width="100" height="100" fill="url(#bloom)"/>
<rect width="100" height="100" fill="url(#floor)"/>
"##,
    );
    if detail == FlowDetail::Full {
        svg.push_str(&flow_glyph(8.0, 8.0, 8.0, 0.9));
    }
    svg
}

/// The waves, from x = 0 to `width`; they repeat every [`PERIOD`], gradients included.
fn flow_waves(detail: FlowDetail, width: f32) -> String {
    let mut svg = format!(
        r##"<defs>
  <linearGradient id="silk" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="{PERIOD}" y2="0" spreadMethod="repeat">
    <stop offset="0" stop-color="#FFFFFF" stop-opacity="0.3"/>
    <stop offset="0.225" stop-color="#FFFFFF" stop-opacity="0.95"/>
    <stop offset="0.6" stop-color="#FFFFFF" stop-opacity="0.2"/>
    <stop offset="1" stop-color="#FFFFFF" stop-opacity="0.3"/>
  </linearGradient>
  <linearGradient id="veil" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="{PERIOD}" y2="0" spreadMethod="repeat">
    <stop offset="0" stop-color="#FFE3C8" stop-opacity="0.32"/>
    <stop offset="0.3" stop-color="#FFD0E4" stop-opacity="0.14"/>
    <stop offset="0.5" stop-color="#E9D5FF" stop-opacity="0.04"/>
    <stop offset="0.75" stop-color="#FFD0E4" stop-opacity="0.16"/>
    <stop offset="1" stop-color="#FFE3C8" stop-opacity="0.32"/>
  </linearGradient>
  <filter id="soft" filterUnits="userSpaceOnUse" x="-10" y="-10" width="{}" height="120"><feGaussianBlur stdDeviation="1.1"/></filter>
</defs>
"##,
        width + 20.0
    );

    // The soft bands behind, wide and pale.
    let veils = [
        Ribbon {
            y0: 42.0,
            amp: 9.0,
            freq: 1.0,
            phase: 0.9,
            half: 14.0,
            swell_freq: 0.5,
            swell_phase: 2.2,
        },
        Ribbon {
            y0: 60.0,
            amp: 6.0,
            freq: 1.5,
            phase: 2.6,
            half: 8.0,
            swell_freq: 1.0,
            swell_phase: 0.4,
        },
        Ribbon {
            y0: 28.0,
            amp: 5.0,
            freq: 0.5,
            phase: 4.1,
            half: 6.0,
            swell_freq: 1.0,
            swell_phase: 4.0,
        },
    ];
    let (veil_opacity, blur) = match detail {
        FlowDetail::Full => ([0.75, 0.6, 0.45], true),
        FlowDetail::Small => ([0.9, 0.75, 0.0], false),
    };
    for (ribbon, opacity) in veils.iter().zip(veil_opacity) {
        if opacity == 0.0 {
            continue;
        }
        let filter = if blur { r#" filter="url(#soft)""# } else { "" };
        svg.push_str(&format!(
            "<path d=\"{}\" fill=\"url(#veil)\" opacity=\"{opacity}\"{filter}/>\n",
            ribbon.outline(width)
        ));
    }

    // The silk: twisting bundles of fine lines, the main one along the big wave and a fainter
    // one crossing it.
    let silk = Ribbon {
        y0: 47.0,
        amp: 11.0,
        freq: 1.0,
        phase: 0.9,
        half: 15.0,
        swell_freq: 1.0,
        swell_phase: 0.2,
    };
    let echo = Ribbon {
        y0: 55.0,
        amp: 7.0,
        freq: 1.5,
        phase: 3.6,
        half: 9.0,
        swell_freq: 0.5,
        swell_phase: 3.0,
    };
    match detail {
        FlowDetail::Full => {
            for (ribbon, lines, strength) in [(&echo, 14, 0.45), (&silk, 26, 1.0)] {
                for i in 0..lines {
                    let t = -1.0 + 2.0 * i as f32 / (lines - 1) as f32;
                    // Brighter towards the middle of the bundle.
                    let opacity = strength * (0.18 + 0.55 * (1.0 - t.abs()).powf(1.4));
                    svg.push_str(&format!(
                        "<path d=\"{}\" fill=\"none\" stroke=\"url(#silk)\" stroke-width=\"0.3\" opacity=\"{opacity:.2}\"/>\n",
                        polyline(&ribbon.strand(width, t))
                    ));
                }
            }
            // A glowing crest line.
            let crest = polyline(&silk.strand(width, 0.0));
            svg.push_str(&format!(
                "<path d=\"{crest}\" fill=\"none\" stroke=\"#FFFFFF\" stroke-width=\"2.6\" opacity=\"0.4\" filter=\"url(#soft)\"/>\n<path d=\"{crest}\" fill=\"none\" stroke=\"url(#silk)\" stroke-width=\"0.9\" stroke-linecap=\"round\"/>\n"
            ));
        }
        FlowDetail::Small => {
            svg.push_str(&format!(
                "<path d=\"{}\" fill=\"url(#silk)\" opacity=\"0.45\"/>\n",
                band(&silk.strand(width, -0.35), &silk.strand(width, 0.35))
            ));
            svg.push_str(&format!(
                "<path d=\"{}\" fill=\"none\" stroke=\"url(#silk)\" stroke-width=\"3.2\" stroke-linecap=\"round\"/>\n",
                polyline(&silk.strand(width, 0.0))
            ));
        }
    }
    svg
}
