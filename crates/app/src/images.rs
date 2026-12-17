//! Artwork in memory: image handles, least recently shown out first, plus each picture's
//! dominant colour (for header gradients and tints). The dynamic accent reads their pixels: see
//! [`crate::ui::accent`].
//!
//! Pictures load when they come into view: [`crate::ui::widgets::cover::art`] asks for what it
//! misses with [`Message::WantPicture`]. The backend keeps them on disk, so that one evicted
//! here comes back at once.
use crate::app::Message;
use crate::backend::{BackendHandle, RgbaImage};
use crate::ui::accent::Pixels;
use dz_core::Picture;
use iced::widget::image::Handle;
use iced::{Color, Task};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Decoded pictures kept in memory, in bytes: about 230 covers, or many more thumbnails.
const BUDGET: usize = 96 * 1024 * 1024;
/// A picture a view showed this recently is never evicted for the budget: a page that holds
/// more pictures than the budget (a long home page) would otherwise evict the covers on screen,
/// ask for them again at once, and so on: they flickered.
const PROTECT: Duration = Duration::from_secs(3);
/// Past this many times the budget, even pictures just shown go: memory stays bounded.
const HARD_LIMIT: usize = 4;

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
    /// When a view last showed it.
    shown: Cell<Instant>,
    added: u64,
}

pub struct Images {
    entries: HashMap<Key, Entry>,
    colors: HashMap<String, Color>,
    loading: HashSet<Key>,
    bytes: usize,
    budget: usize,
    /// See [`PROTECT`].
    protect: Duration,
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
        Self::with_limits(budget, PROTECT)
    }

    fn with_limits(budget: usize, protect: Duration) -> Self {
        Self {
            entries: HashMap::new(),
            colors: HashMap::new(),
            loading: HashSet::new(),
            bytes: 0,
            budget,
            protect,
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
            entry.shown.set(Instant::now());
            // A larger picture than needed is fine.
            Some((&entry.handle, d == detail || d == Detail::Full))
        })
    }

    pub fn color(&self, picture: &Picture) -> Option<Color> {
        self.colors.get(&picture.md5).copied()
    }

    /// The decoded pixels of the picture `md5`, the cover rather than the thumbnail, shared
    /// rather than copied.
    pub fn pixels(&self, md5: &str) -> Option<Pixels> {
        [Detail::Full, Detail::Thumb]
            .into_iter()
            .find_map(
                |detail| match &self.entries.get(&(md5.to_owned(), detail))?.handle {
                    Handle::Rgba {
                        width,
                        height,
                        pixels,
                        ..
                    } => Some(Pixels {
                        width: *width,
                        height: *height,
                        rgba: Arc::new(pixels.clone()),
                    }),
                    _ => None,
                },
            )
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
        let now = Instant::now();
        let entry = Entry {
            handle: Handle::from_rgba(image.width, image.height, image.pixels),
            bytes,
            shown: Cell::new(now),
            added: self.clock,
        };
        self.bytes += bytes;
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes;
        }
        while self.bytes > self.budget && self.entries.len() > 1 {
            let Some((key, shown)) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| (e.shown.get(), e.added))
                .map(|(key, e)| (key.clone(), e.shown.get()))
            else {
                break;
            };
            // Everything left was on screen a moment ago: go over the budget rather than
            // evict what is in view, up to the hard limit.
            let recent = now.saturating_duration_since(shown) < self.protect;
            if recent && self.bytes <= self.budget.saturating_mul(HARD_LIMIT) {
                break;
            }
            match self.entries.remove(&key) {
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
        let mut images = Images::with_limits(3 * 16, Duration::ZERO);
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

    /// A page with more covers than the budget: the ones just shown stay (they flickered),
    /// and memory still stops at the hard limit.
    #[test]
    fn pictures_on_screen_are_not_evicted_but_memory_stays_bounded() {
        let image = || {
            Arc::new(RgbaImage {
                width: 2,
                height: 2,
                pixels: vec![9; 16],
            })
        };
        let picture = |md5: String| Picture {
            md5,
            kind: "cover".into(),
        };
        let mut images = Images::with_limits(3 * 16, Duration::from_secs(60));
        for i in 0..6 {
            images.insert((format!("p{i}"), Detail::Full), image());
        }
        for i in 0..6 {
            assert!(
                images
                    .get(&picture(format!("p{i}")), Detail::Full)
                    .is_some(),
                "p{i}"
            );
        }
        assert_eq!(images.bytes, 6 * 16);
        for i in 6..40 {
            images.insert((format!("p{i}"), Detail::Full), image());
        }
        assert!(images.bytes <= 4 * 3 * 16, "{}", images.bytes);
        assert!(images
            .entries
            .contains_key(&("p39".to_owned(), Detail::Full)));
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
}
