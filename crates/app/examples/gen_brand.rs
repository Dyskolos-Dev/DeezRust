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
//!   `build.rs` and used by the installer.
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
    println!("wrote {}", out.display());
}
