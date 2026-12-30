//! The dynamic accent: the colour of the cover playing, as the accent of the whole UI.
//!
//! [`vibrant`] picks the cover's most vivid colour that covers enough of it, in OKLab, a space
//! where distances and lightness match what the eye sees; [`fit`] then moves its lightness until
//! it reads on the theme. Each cover is looked at once, off the UI thread, and remembered by its
//! md5. When the track changes, the accent stays as it is until the next cover's colour is
//! known, then fades to it in [`FADE`].
use crate::app::{App, Message};
use crate::backend::RgbaImage;
use crate::ui::palette::Preset;
use crate::ui::theme::contrast;
use iced::{Color, Task};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the accent takes to go from one cover's colour to the next.
pub const FADE: Duration = Duration::from_millis(400);

/// The accent against the window, the panels and the cards: what marks and icons need (WCAG).
pub const MARK_CONTRAST: f32 = 3.0;

/// A cover is looked at through a grid this many samples wide and high.
const GRID: u32 = 32;
/// Hue buckets, 10° each.
const HUES: usize = 36;
/// Darker than this is near black, lighter near white (OKLab lightness).
const MIN_LIGHTNESS: f32 = 0.2;
const MAX_LIGHTNESS: f32 = 0.94;
/// Less colourful than this is grey (OKLab chroma).
const MIN_CHROMA: f32 = 0.04;
/// The share of the cover a colour must cover to be its colour: 1/32, about 3 %.
const MIN_SHARE: usize = 32;
/// Covers remembered; beyond, the memory starts again (a colour takes a few bytes).
const REMEMBERED: usize = 1024;

/// Decoded RGBA pixels, shared rather than copied.
#[derive(Clone)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<dyn AsRef<[u8]> + Send + Sync>,
}

impl Pixels {
    pub fn decoded(image: Arc<RgbaImage>) -> Self {
        struct Decoded(Arc<RgbaImage>);
        impl AsRef<[u8]> for Decoded {
            fn as_ref(&self) -> &[u8] {
                &self.0.pixels
            }
        }
        Self {
            width: image.width,
            height: image.height,
            rgba: Arc::new(Decoded(image)),
        }
    }
}

/// A colour in OKLab.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lab {
    l: f32,
    a: f32,
    b: f32,
}

impl Lab {
    fn chroma(self) -> f32 {
        self.a.hypot(self.b)
    }

    /// The hue, in degrees from 0 to 360.
    fn hue(self) -> f32 {
        self.b.atan2(self.a).to_degrees().rem_euclid(360.0)
    }

    /// The same hue at `chroma`.
    fn with_chroma(self, chroma: f32) -> Self {
        let now = self.chroma();
        if now <= f32::EPSILON {
            return self;
        }
        let k = chroma / now;
        Lab {
            a: self.a * k,
            b: self.b * k,
            ..self
        }
    }

    fn from_color(c: Color) -> Self {
        let lin = |c: f32| {
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let (r, g, b) = (lin(c.r), lin(c.g), lin(c.b));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        Lab {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        }
    }

    /// Linear sRGB, which may fall outside 0 to 1 when the colour is out of gamut.
    fn linear(self) -> [f32; 3] {
        let l = (self.l + 0.396_337_78 * self.a + 0.215_803_76 * self.b).powi(3);
        let m = (self.l - 0.105_561_346 * self.a - 0.063_854_17 * self.b).powi(3);
        let s = (self.l - 0.089_484_18 * self.a - 1.291_485_5 * self.b).powi(3);
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    }

    /// Back to sRGB, clipped.
    fn to_color(self) -> Color {
        let gamma = |c: f32| {
            let c = c.clamp(0.0, 1.0);
            if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        };
        let [r, g, b] = self.linear();
        Color::from_rgb(gamma(r), gamma(g), gamma(b))
    }

    /// Back to sRGB, losing chroma rather than hue or lightness when it does not fit.
    fn to_color_in_gamut(self) -> Color {
        let fits = |lab: Lab| {
            lab.linear()
                .iter()
                .all(|c| (-1e-4..=1.0 + 1e-4).contains(c))
        };
        if fits(self) {
            return self.to_color();
        }
        let (mut low, mut high) = (0.0, self.chroma());
        for _ in 0..20 {
            let mid = (low + high) / 2.0;
            if fits(self.with_chroma(mid)) {
                low = mid;
            } else {
                high = mid;
            }
        }
        self.with_chroma(low).to_color()
    }
}

/// What a hue bucket gathered.
#[derive(Debug, Clone, Copy, Default)]
struct Bucket {
    weight: f32,
    count: usize,
    /// Weighted sums of L, a, b.
    sum: [f32; 3],
}

impl Bucket {
    fn add(&mut self, lab: Lab, weight: f32) {
        self.weight += weight;
        self.count += 1;
        self.sum[0] += lab.l * weight;
        self.sum[1] += lab.a * weight;
        self.sum[2] += lab.b * weight;
    }

    fn merge(self, other: Bucket) -> Bucket {
        Bucket {
            weight: self.weight + other.weight,
            count: self.count + other.count,
            sum: [0, 1, 2].map(|i| self.sum[i] + other.sum[i]),
        }
    }

    fn mean(self) -> Lab {
        let [l, a, b] = self.sum.map(|s| s / self.weight);
        Lab { l, a, b }
    }
}

/// How welcome a lightness is: mid tones most, near black and near white least.
fn lightness_preference(l: f32) -> f32 {
    (1.0 - ((l - 0.65) / 0.5).powi(2)).max(0.15)
}

/// The vivid colour that stands for a cover, or `None` when it is grey (or near black, or near
/// white) all over.
///
/// The cover is sampled on a 32 × 32 grid. Each sample that is neither grey, near black nor near
/// white votes for its hue (in 10° buckets) with a weight that grows with its chroma and with how
/// close to mid lightness it is. The hue with the most weight, its neighbours included, wins;
/// its mean colour is then made vivid: more chroma, a mid lightness.
pub fn vibrant(width: u32, height: u32, rgba: &[u8]) -> Option<Color> {
    let pixels = width as usize * height as usize;
    if pixels == 0 || rgba.len() < pixels * 4 {
        return None;
    }
    let (columns, rows) = (GRID.min(width), GRID.min(height));
    let mut buckets = [Bucket::default(); HUES];
    let mut samples = 0;
    for row in 0..rows {
        let y = (2 * row + 1) * height / (2 * rows);
        for column in 0..columns {
            let x = (2 * column + 1) * width / (2 * columns);
            let i = (y as usize * width as usize + x as usize) * 4;
            let [r, g, b, a] = [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]];
            samples += 1;
            if a < 128 {
                continue;
            }
            let lab = Lab::from_color(Color::from_rgb8(r, g, b));
            let chroma = lab.chroma();
            if !(MIN_LIGHTNESS..=MAX_LIGHTNESS).contains(&lab.l) || chroma < MIN_CHROMA {
                continue;
            }
            let weight = (chroma / 0.1).min(2.5) * lightness_preference(lab.l);
            let bucket = (lab.hue() / (360.0 / HUES as f32)) as usize % HUES;
            buckets[bucket].add(lab, weight);
        }
    }
    let cluster = |i: usize| {
        buckets[(i + HUES - 1) % HUES]
            .merge(buckets[i])
            .merge(buckets[(i + 1) % HUES])
    };
    let best = (0..HUES)
        .map(cluster)
        .max_by(|a, b| a.weight.total_cmp(&b.weight))?;
    if best.count == 0 || best.count * MIN_SHARE < samples {
        return None;
    }
    let mean = best.mean();
    if mean.chroma() < MIN_CHROMA {
        return None;
    }
    let vivid = Lab {
        l: mean.l.clamp(0.55, 0.78),
        ..mean.with_chroma((mean.chroma() * 1.15).clamp(0.12, 0.26))
    };
    Some(vivid.to_color_in_gamut())
}

/// `color`, its lightness moved away from the theme's (hue and chroma kept as far as sRGB
/// allows) until it reads at [`MARK_CONTRAST`] on the window, the panels and the cards.
pub fn fit(color: Color, preset: &Preset) -> Color {
    let grounds = [preset.bg, preset.surface, preset.card];
    let reads = |c: Color| grounds.iter().all(|g| contrast(c, *g) >= MARK_CONTRAST);
    if reads(color) {
        return color;
    }
    let lab = Lab::from_color(color);
    let toward = if preset.dark { 1.0 } else { 0.0 };
    (1..=50)
        .map(|step| {
            Lab {
                l: lab.l + (toward - lab.l) * step as f32 / 50.0,
                ..lab
            }
            .to_color_in_gamut()
        })
        .find(|c| reads(*c))
        .unwrap_or(preset.text)
}

/// `a` to `b` at `t` (0 to 1), through OKLab: no muddy grey half-way between two hues.
pub fn blend(a: Color, b: Color, t: f32) -> Color {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let (x, y) = (Lab::from_color(a), Lab::from_color(b));
    let at = |p: f32, q: f32| p + (q - p) * t;
    Lab {
        l: at(x.l, y.l),
        a: at(x.a, y.a),
        b: at(x.b, y.b),
    }
    .to_color()
}

/// Smooth start, smooth end.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What the dynamic accent knows and shows.
#[derive(Debug)]
pub struct DynamicAccent {
    /// Each cover looked at, by md5: its colour, or `None` when it is grey.
    colors: HashMap<String, Option<Color>>,
    /// Covers being looked at.
    pending: HashSet<String>,
    /// The cover colour shown (`Some(None)`: the chosen accent, the cover being grey); `None`
    /// until one is known, and the first one then shows at once.
    shown: Option<Option<Color>>,
    /// The colour faded from, and since when.
    fade: Option<(Color, Instant)>,
    /// The animation clock.
    now: Instant,
}

impl Default for DynamicAccent {
    fn default() -> Self {
        Self {
            colors: HashMap::new(),
            pending: HashSet::new(),
            shown: None,
            fade: None,
            now: Instant::now(),
        }
    }
}

impl DynamicAccent {
    /// What the cover `md5` gave: its colour, `Some(None)` when it is grey, `None` when it was
    /// not looked at yet.
    pub fn known(&self, md5: &str) -> Option<Option<Color>> {
        self.colors.get(md5).copied()
    }

    /// The accent now, on `preset`, `chosen` standing in for grey covers and until a cover is
    /// known.
    pub fn color(&self, preset: &Preset, chosen: Color) -> Color {
        let target = self.target(preset, chosen);
        match self.fade {
            Some((from, start)) => blend(from, target, ease(self.progress(start))),
            None => target,
        }
    }

    /// [`Self::color`] once the fade is over.
    pub fn target(&self, preset: &Preset, chosen: Color) -> Color {
        match self.shown {
            Some(Some(color)) => fit(color, preset),
            _ => chosen,
        }
    }

    fn progress(&self, start: Instant) -> f32 {
        self.now.saturating_duration_since(start).as_secs_f32() / FADE.as_secs_f32()
    }

    /// Going from one colour to the next: frames are needed.
    pub fn fading(&self) -> bool {
        self.fade.is_some()
    }

    /// Moves the animation clock on.
    pub fn tick(&mut self, now: Instant) {
        self.now = self.now.max(now);
        if let Some((_, start)) = self.fade {
            if self.progress(start) >= 1.0 {
                self.fade = None;
            }
        }
    }

    /// Shows `color` (the chosen accent when `None`), fading from `from`, the accent until now,
    /// when `animate`.
    fn settle(&mut self, color: Option<Color>, from: Color, animate: bool) {
        if self.shown == Some(color) {
            return;
        }
        let first = self.shown.is_none();
        self.shown = Some(color);
        self.fade = if animate && !first {
            let now = Instant::now().max(self.now);
            self.now = now;
            Some((from, now))
        } else {
            None
        };
    }

    /// Turned off: the next colour shows at once. What was learnt stays.
    fn forget(&mut self) {
        self.shown = None;
        self.fade = None;
    }

    fn learn(&mut self, md5: String, color: Option<Color>) {
        self.pending.remove(&md5);
        if self.colors.len() >= REMEMBERED {
            self.colors.clear();
        }
        self.colors.insert(md5, color);
    }

    /// Looks at a cover off the UI thread.
    fn extract(&mut self, md5: String, pixels: Pixels) -> Task<Message> {
        if !self.pending.insert(md5.clone()) {
            return Task::none();
        }
        Task::perform(
            async move {
                let look = move || vibrant(pixels.width, pixels.height, (*pixels.rgba).as_ref());
                let color = tokio::task::spawn_blocking(look).await.unwrap_or(None);
                (md5, color)
            },
            |(md5, color)| Message::AccentExtracted(md5, color),
        )
    }
}

impl App {
    /// The md5 of the cover playing, when there is one.
    fn playing_cover(&self) -> Option<&str> {
        self.playback
            .track
            .as_ref()
            .map(|t| t.album.cover.md5.as_str())
    }

    /// Brings the dynamic accent in line with the track playing: its cover's colour when known
    /// (fading to it), a look at the cover when it is loaded but not looked at; otherwise the
    /// accent stays as it is until the cover comes.
    pub fn sync_accent(&mut self) -> Task<Message> {
        if !self.settings.appearance.dynamic_accent {
            self.dynamic_accent.forget();
            return Task::none();
        }
        let Some(md5) = self.playing_cover().map(str::to_owned) else {
            // Nothing playing any more: the last colour stays.
            return Task::none();
        };
        let known = if md5.is_empty() {
            Some(None)
        } else {
            self.dynamic_accent.known(&md5)
        };
        match known {
            Some(color) => {
                let from = self.accent();
                let animate = self.settings.appearance.animations;
                self.dynamic_accent.settle(color, from, animate);
                Task::none()
            }
            None => match self.images.pixels(&md5) {
                Some(pixels) => self.dynamic_accent.extract(md5, pixels),
                // On its way: `Message::Picture` brings it.
                None => Task::none(),
            },
        }
    }

    /// The picture `md5` is the cover playing, and its colour is wanted but neither known nor
    /// being looked for.
    pub fn accent_awaits(&self, md5: &str) -> bool {
        self.settings.appearance.dynamic_accent
            && !md5.is_empty()
            && self.playing_cover() == Some(md5)
            && self.dynamic_accent.known(md5).is_none()
            && !self.dynamic_accent.pending.contains(md5)
    }

    /// Looks at the cover playing, just decoded.
    pub fn extract_accent(&mut self, md5: &str, image: &Arc<RgbaImage>) -> Task<Message> {
        self.dynamic_accent
            .extract(md5.to_owned(), Pixels::decoded(image.clone()))
    }

    /// A cover was looked at.
    pub fn accent_extracted(&mut self, md5: String, color: Option<Color>) -> Task<Message> {
        self.dynamic_accent.learn(md5, color);
        self.sync_accent()
    }
}
