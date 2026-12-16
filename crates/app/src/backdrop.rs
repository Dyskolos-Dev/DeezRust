//! The blurred, darkened copy of a cover behind the full-screen player.
//!
//! A cover is shrunk to [`SIDE`] pixels, blurred and darkened on a thread of its own, then
//! drawn stretched over the window: the GPU's linear filtering smooths it further. One is kept
//! per cover, so a track coming back finds its backdrop ready.
use iced::widget::image::Handle;
use std::collections::{HashMap, HashSet, VecDeque};

/// Side of a backdrop, in pixels: small, it is only ever seen through a blur.
const SIDE: u32 = 48;
/// How many backdrops are kept (about 9 KB each).
const KEPT: usize = 48;
/// Box blur passes (three approach a Gaussian) and their radius.
const PASSES: usize = 3;
const RADIUS: usize = 3;
/// How much of the colour is kept: the text on top stays readable.
const BRIGHTNESS: f32 = 0.62;

/// Backdrops ready or being made, by cover md5.
#[derive(Default)]
pub struct Backdrops {
    ready: HashMap<String, Handle>,
    order: VecDeque<String>,
    pending: HashSet<String>,
}

impl Backdrops {
    pub fn get(&self, md5: &str) -> Option<&Handle> {
        self.ready.get(md5)
    }

    /// Whether the backdrop of `md5` should be made now: neither there nor on its way.
    pub fn start(&mut self, md5: &str) -> bool {
        !md5.is_empty() && !self.ready.contains_key(md5) && self.pending.insert(md5.to_owned())
    }

    pub fn insert(&mut self, md5: String, backdrop: Option<Handle>) {
        self.pending.remove(&md5);
        let Some(handle) = backdrop else {
            return;
        };
        if self.ready.insert(md5.clone(), handle).is_none() {
            self.order.push_back(md5);
        }
        while self.order.len() > KEPT {
            if let Some(oldest) = self.order.pop_front() {
                self.ready.remove(&oldest);
            }
        }
    }
}

/// Makes the backdrop of a decoded cover off the UI thread.
pub async fn make(cover: Handle) -> Option<Handle> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("backdrop".into())
        .spawn(move || {
            let _ = sender.send(from_handle(&cover));
        })
        .ok()?;
    receiver.await.ok().flatten()
}

fn from_handle(cover: &Handle) -> Option<Handle> {
    let Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = cover
    else {
        return None;
    };
    let pixels = blur(*width, *height, pixels)?;
    Some(Handle::from_rgba(SIDE, SIDE, pixels))
}

/// The RGBA8 pixels of a [`SIDE`]² blurred, darkened copy of an image.
pub fn blur(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let side = SIDE as usize;
    // Shrink by averaging every source pixel that falls into each target pixel.
    let mut small = vec![[0.0f32; 3]; side * side];
    for (ty, row) in small.chunks_mut(side).enumerate() {
        let (y0, y1) = span(ty, side, h);
        for (tx, out) in row.iter_mut().enumerate() {
            let (x0, x1) = span(tx, side, w);
            let mut sum = [0.0f32; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 4;
                    for (s, &v) in sum.iter_mut().zip(&rgba[i..i + 3]) {
                        *s += f32::from(v);
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            *out = sum.map(|s| s / n);
        }
    }
    for _ in 0..PASSES {
        small = box_pass(&small, side, true);
        small = box_pass(&small, side, false);
    }
    let mut out = Vec::with_capacity(side * side * 4);
    for px in small {
        let [r, g, b] = px.map(|c| (c * BRIGHTNESS).round().clamp(0.0, 255.0) as u8);
        out.extend_from_slice(&[r, g, b, 255]);
    }
    Some(out)
}

/// The source pixels `[start, end)` that target pixel `i` of `n` covers in `len` pixels.
fn span(i: usize, n: usize, len: usize) -> (usize, usize) {
    let start = i * len / n;
    let end = ((i + 1) * len / n).max(start + 1).min(len);
    (start.min(len - 1), end)
}

/// One horizontal or vertical box blur pass, the edges repeated.
fn box_pass(src: &[[f32; 3]], side: usize, horizontal: bool) -> Vec<[f32; 3]> {
    let at = |line: usize, k: usize| {
        if horizontal {
            src[line * side + k]
        } else {
            src[k * side + line]
        }
    };
    let mut out = vec![[0.0f32; 3]; side * side];
    let window = (2 * RADIUS + 1) as f32;
    for line in 0..side {
        for k in 0..side {
            let mut sum = [0.0f32; 3];
            for d in 0..=2 * RADIUS {
                let j = (k + d).saturating_sub(RADIUS).min(side - 1);
                for (s, v) in sum.iter_mut().zip(at(line, j)) {
                    *s += v;
                }
            }
            let index = if horizontal {
                line * side + k
            } else {
                k * side + line
            };
            out[index] = sum.map(|s| s / window);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backdrop_is_small_dark_and_smooth() {
        // Left half red, right half blue.
        let (w, h) = (100u32, 80u32);
        let mut rgba = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let px = if x < w / 2 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                };
                rgba.extend_from_slice(&px);
            }
        }
        let out = blur(w, h, &rgba).unwrap();
        assert_eq!(out.len(), (SIDE * SIDE * 4) as usize);
        let px = |x: u32, y: u32| {
            let i = ((y * SIDE + x) * 4) as usize;
            [out[i], out[i + 1], out[i + 2]]
        };
        // Darkened at the edges, blended in the middle.
        let left = px(0, 10);
        assert!(left[0] > 140 && left[0] < 170 && left[2] < 10, "{left:?}");
        let middle = px(SIDE / 2, 10);
        assert!(middle[0] > 40 && middle[2] > 40, "{middle:?}");
        assert!(blur(0, 0, &[]).is_none());
    }

    #[test]
    fn backdrops_are_made_once_and_the_oldest_go() {
        let mut backdrops = Backdrops::default();
        assert!(backdrops.start("a"));
        assert!(!backdrops.start("a"), "already on its way");
        assert!(!backdrops.start(""), "no picture");
        let handle = || Some(Handle::from_rgba(1, 1, vec![0; 4]));
        backdrops.insert("a".into(), handle());
        assert!(backdrops.get("a").is_some());
        assert!(!backdrops.start("a"), "already there");
        for i in 0..KEPT {
            backdrops.insert(i.to_string(), handle());
        }
        assert!(backdrops.get("a").is_none());
        assert_eq!(backdrops.ready.len(), KEPT);
        // A failure lets it be tried again.
        assert!(backdrops.start("b"));
        backdrops.insert("b".into(), None);
        assert!(backdrops.start("b"));
    }
}
