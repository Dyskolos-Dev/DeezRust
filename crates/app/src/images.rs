//! Artwork in memory: image handles, least recently shown out first, plus each picture's
//! dominant colour (for the dynamic accent and header gradients).
//!
//! Pictures load when they come into view: [`crate::ui::widgets::cover::art`] asks for what it
//! misses with [`Message::WantPicture`]. The backend keeps them on disk, so that one evicted
//! here comes back at once.
use crate::app::Message;
use crate::backend::{BackendHandle, RgbaImage};
use dz_core::Picture;
use iced::widget::image::Handle;
use iced::{Color, Task};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Decoded pictures kept in memory, in bytes: about 230 covers, or many more thumbnails.
const BUDGET: usize = 96 * 1024 * 1024;

/// How large a picture is fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Detail {
    /// Rows and lists.
    Thumb,
    /// Cards and headers.
    Full,
}

impl Detail {
    /// What an artwork `side` logical pixels wide needs (with room for HiDPI screens).
    pub fn for_side(side: f32) -> Self {
        if side <= 64.0 {
            Detail::Thumb
        } else {
            Detail::Full
        }
    }

    pub fn pixels(self) -> u32 {
        match self {
            Detail::Thumb => 112,
            Detail::Full => 320,
        }
    }
}

pub type Key = (String, Detail);

struct Entry {
    handle: Handle,
    bytes: usize,
    /// The clock when a view last showed it.
    shown: Cell<u64>,
    added: u64,
}

pub struct Images {
    entries: HashMap<Key, Entry>,
    colors: HashMap<String, Color>,
    loading: HashSet<Key>,
    bytes: usize,
    budget: usize,
    /// Moves on with each picture added.
    clock: u64,
    /// Part of what makes a wanted picture new: see [`Images::retry`].
    pub attempt: u32,
}

impl Default for Images {
    fn default() -> Self {
        Self::with_budget(BUDGET)
    }
}

impl Images {
    fn with_budget(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            colors: HashMap::new(),
            loading: HashSet::new(),
            bytes: 0,
            budget,
            clock: 0,
            attempt: 0,
        }
    }

    /// The picture, and whether it has the detail asked for: the other one stands in meanwhile.
    pub fn get(&self, picture: &Picture, detail: Detail) -> Option<(&Handle, bool)> {
        let other = match detail {
            Detail::Thumb => Detail::Full,
            Detail::Full => Detail::Thumb,
        };
        [detail, other].into_iter().find_map(|d| {
            let entry = self.entries.get(&(picture.md5.clone(), d))?;
            entry.shown.set(self.clock);
            // A larger picture than needed is fine.
            Some((&entry.handle, d == detail || d == Detail::Full))
        })
    }

    pub fn color(&self, picture: &Picture) -> Option<Color> {
        self.colors.get(&picture.md5).copied()
    }

    /// Fetches a picture unless it is there or on its way.
    pub fn want(
        &mut self,
        backend: &BackendHandle,
        picture: &Picture,
        detail: Detail,
    ) -> Task<Message> {
        let key = (picture.md5.clone(), detail);
        if picture.md5.is_empty()
            || self.entries.contains_key(&key)
            || !self.loading.insert(key.clone())
        {
            return Task::none();
        }
        Task::perform(
            backend.picture(picture.clone(), detail.pixels()),
            move |result| Message::Picture(key.clone(), result.map(Arc::new)),
        )
    }

    pub fn insert(&mut self, key: Key, image: Arc<RgbaImage>) {
        self.loading.remove(&key);
        self.colors
            .entry(key.0.clone())
            .or_insert_with(|| dominant_color(&image));
        let image = Arc::unwrap_or_clone(image);
        let bytes = image.pixels.len();
        self.clock += 1;
        let entry = Entry {
            handle: Handle::from_rgba(image.width, image.height, image.pixels),
            bytes,
            shown: Cell::new(self.clock),
            added: self.clock,
        };
        self.bytes += bytes;
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes;
        }
        while self.bytes > self.budget && self.entries.len() > 1 {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, e)| (e.shown.get(), e.added))
                .map(|(key, _)| key.clone());
            match oldest.and_then(|key| self.entries.remove(&key)) {
                Some(entry) => self.bytes -= entry.bytes,
                None => break,
            }
        }
    }

    /// Asks again for the pictures in view that failed (the network is back).
    pub fn retry(&mut self) {
        self.attempt += 1;
    }

    /// Lets a failed picture be fetched again later.
    pub fn failed(&mut self, key: &Key) {
        self.loading.remove(key);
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
    fn the_least_recently_shown_picture_goes_first() {
        let image = || {
            Arc::new(RgbaImage {
                width: 2,
                height: 2,
                pixels: vec![9; 16],
            })
        };
        let picture = |md5: &str| Picture {
            md5: md5.into(),
            kind: "cover".into(),
        };
        let key = |md5: &str| (md5.to_owned(), Detail::Full);
        let mut images = Images::with_budget(3 * 16);
        for md5 in ["a", "b", "c"] {
            images.insert(key(md5), image());
        }
        assert!(images.get(&picture("a"), Detail::Full).is_some());
        images.insert(key("d"), image());
        assert!(images.get(&picture("b"), Detail::Full).is_none());
        for md5 in ["a", "c", "d"] {
            assert!(images.entries.contains_key(&key(md5)), "{md5}");
        }
        assert_eq!(images.bytes, 3 * 16);
        assert!(images.color(&picture("b")).is_some(), "colours stay");
        // Replacing one does not count twice.
        images.insert(key("d"), image());
        assert_eq!(images.bytes, 3 * 16);
    }

    #[test]
    fn a_thumbnail_stands_in_for_a_cover_until_it_comes() {
        let image = Arc::new(RgbaImage {
            width: 1,
            height: 1,
            pixels: vec![0; 4],
        });
        let picture = Picture {
            md5: "a".into(),
            kind: "cover".into(),
        };
        let mut images = Images::default();
        images.insert(("a".into(), Detail::Thumb), image.clone());
        let exact = |images: &Images, d| images.get(&picture, d).map(|(_, exact)| exact);
        assert_eq!(exact(&images, Detail::Full), Some(false));
        assert_eq!(exact(&images, Detail::Thumb), Some(true));
        images.insert(("a".into(), Detail::Full), image);
        assert_eq!(exact(&images, Detail::Full), Some(true));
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
