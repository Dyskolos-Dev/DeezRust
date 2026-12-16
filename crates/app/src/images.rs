//! Artwork cache: image handles plus each picture's dominant colour (for the dynamic accent
//! and header gradients).
use crate::app::Message;
use crate::backend::{BackendHandle, RgbaImage};
use dz_core::Picture;
use iced::widget::image::Handle;
use iced::{Color, Task};
use std::collections::HashMap;
use std::sync::Arc;

/// Every picture is fetched once, at this size (enough for headers on HiDPI screens).
pub const SIZE: u32 = 320;

#[derive(Default)]
pub struct Images {
    handles: HashMap<String, Handle>,
    colors: HashMap<String, Color>,
    /// Every picture asked for, by key.
    requested: HashMap<String, Picture>,
}

impl Images {
    pub fn get(&self, picture: &Picture) -> Option<&Handle> {
        self.handles.get(&picture.md5)
    }

    pub fn color(&self, picture: &Picture) -> Option<Color> {
        self.colors.get(&picture.md5).copied()
    }

    /// Fetches the pictures not cached or in flight yet.
    pub fn want<'p>(
        &mut self,
        backend: &BackendHandle,
        pictures: impl IntoIterator<Item = &'p Picture>,
    ) -> Task<Message> {
        let mut tasks = Vec::new();
        for picture in pictures {
            if picture.md5.is_empty() || self.requested.contains_key(&picture.md5) {
                continue;
            }
            self.requested.insert(picture.md5.clone(), picture.clone());
            let key = picture.md5.clone();
            tasks.push(Task::perform(
                backend.picture(picture.clone(), SIZE),
                move |result| Message::Picture(key.clone(), result.map(Arc::new)),
            ));
        }
        Task::batch(tasks)
    }

    pub fn insert(&mut self, key: String, image: &RgbaImage) {
        self.colors.insert(key.clone(), dominant_color(image));
        self.handles.insert(
            key,
            Handle::from_rgba(image.width, image.height, image.pixels.clone()),
        );
    }

    /// Pictures asked for but not loaded yet.
    #[cfg(test)]
    pub fn pending(&self) -> Vec<Picture> {
        self.requested
            .iter()
            .filter(|(key, _)| !self.handles.contains_key(*key))
            .map(|(_, p)| p.clone())
            .collect()
    }

    /// Lets a failed picture be fetched again later.
    pub fn forget(&mut self, key: &str) {
        self.requested.remove(key);
    }
}

/// The most common reasonably saturated colour of an image (coarse 4-bit-per-channel buckets,
/// weighted by saturation so a grey background does not win).
pub fn dominant_color(image: &RgbaImage) -> Color {
    let mut buckets: HashMap<u16, (f32, [f32; 3])> = HashMap::new();
    for px in image.pixels.as_chunks::<4>().0.iter().step_by(7) {
        let [r, g, b] = [px[0], px[1], px[2]].map(|c| f32::from(c) / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let saturation = if max > 0.0 { (max - min) / max } else { 0.0 };
        let weight = 0.15 + saturation * (0.3 + max);
        let key =
            (u16::from(px[0] >> 4) << 8) | (u16::from(px[1] >> 4) << 4) | u16::from(px[2] >> 4);
        let entry = buckets.entry(key).or_insert((0.0, [0.0; 3]));
        entry.0 += weight;
        entry.1[0] += r * weight;
        entry.1[1] += g * weight;
        entry.1[2] += b * weight;
    }
    buckets
        .values()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(w, sum)| Color::from_rgb(sum[0] / w, sum[1] / w, sum[2] / w))
        .unwrap_or(Color::from_rgb(0.4, 0.3, 0.6))
}

/// Makes an artwork colour usable as an accent: saturated enough, mid lightness.
pub fn accentify(color: Color) -> Color {
    let (h, s, l) = to_hsl(color);
    from_hsl(h, s.max(0.55), l.clamp(0.52, 0.64))
}

fn to_hsl(c: Color) -> (f32, f32, f32) {
    let max = c.r.max(c.g).max(c.b);
    let min = c.r.min(c.g).min(c.b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == c.r {
        ((c.g - c.b) / d).rem_euclid(6.0)
    } else if max == c.g {
        (c.b - c.r) / d + 2.0
    } else {
        (c.r - c.g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color::from_rgb(r + m, g + m, b + m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominant_colour_of_a_flat_image() {
        let image = RgbaImage {
            width: 4,
            height: 4,
            pixels: [200u8, 40, 40, 255].repeat(16),
        };
        let c = dominant_color(&image);
        assert!(c.r > 0.7 && c.g < 0.25 && c.b < 0.25, "{c:?}");
    }

    #[test]
    fn accentify_keeps_hue_and_brightens() {
        let dark_red = Color::from_rgb(0.2, 0.02, 0.02);
        let a = accentify(dark_red);
        assert!(a.r > a.g && a.r > a.b);
        let (_, s, l) = to_hsl(a);
        assert!(s >= 0.54 && (0.51..=0.65).contains(&l));
    }
}
