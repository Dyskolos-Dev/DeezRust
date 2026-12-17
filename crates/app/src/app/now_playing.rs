//! The full-screen "Now Playing" player: its state, its clock and what opens, changes and
//! closes it. The view is [`crate::ui::now_playing`].
use super::*;
use crate::backdrop;
use crate::images::Detail;
use iced::widget::{image, operation};

/// Opening and closing.
const OPEN: Duration = Duration::from_millis(280);
/// The backdrop passing from one track to the next.
const CROSSFADE: Duration = Duration::from_millis(900);
/// Without the mouse moving, the controls and the cursor go after this…
const IDLE: Duration = Duration::from_secs(3);
/// …fading out for this long.
const HIDE: Duration = Duration::from_millis(500);
/// The "up next" panel sliding in or out.
const SLIDE: Duration = Duration::from_millis(260);
/// The cover and title gliding back up when the controls come back.
const REVEAL: Duration = Duration::from_millis(320);

/// What the main area of the full-screen player shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsView {
    Cover,
    Lyrics,
}

#[derive(Debug, Clone)]
pub enum FsMsg {
    /// Opens the player; `true` also makes the window fill the screen.
    Open(bool),
    Close,
    /// F11: opens the player filling the screen, or closes it.
    Toggle,
    /// The window fills the screen, or goes back to a window.
    ToggleOs,
    View(FsView),
    /// The queue button: shows or hides "up next".
    ToggleUpNext,
    /// Shows (`true`) or hides "up next".
    UpNext(bool),
    /// The mouse came over (`true`) or left "up next": over it, the panel stays.
    OverUpNext(bool),
    /// The mouse moved over the player: the controls come back.
    Motion,
    /// A backdrop is ready (`None`: it could not be made).
    Backdrop(String, Option<image::Handle>),
}

/// What is behind the player.
#[derive(Debug, Clone)]
pub enum Layer {
    /// Nothing known about the cover yet: a plain dark stage.
    Plain,
    /// A gradient from the cover's dominant colour, until its blur is ready.
    Tint(Color),
    /// The blurred cover, with its md5.
    Blur(String, image::Handle),
}

impl Layer {
    fn same(&self, other: &Layer) -> bool {
        match (self, other) {
            (Layer::Plain, Layer::Plain) => true,
            (Layer::Tint(a), Layer::Tint(b)) => a == b,
            (Layer::Blur(a, _), Layer::Blur(b, _)) => a == b,
            _ => false,
        }
    }
}

pub struct FullScreen {
    pub view: FsView,
    /// The "up next" panel is shown (or sliding in).
    pub up_next: bool,
    /// When "up next" last slid in or out (`None`: it has not moved since the player opened).
    pub up_next_moved: Option<Instant>,
    /// The mouse is over "up next".
    pub over_up_next: bool,
    /// The window fills the screen.
    pub os: bool,
    pub opened: Instant,
    pub closing: Option<Instant>,
    /// When the mouse last moved.
    pub moved: Instant,
    /// When the mouse brought the controls back while they were going or gone, and how far
    /// down the content was then: it glides back up from there.
    pub revealed: Option<(Instant, f32)>,
    pub backdrop: Layer,
    /// The backdrop fading out under the new one, and since when.
    pub previous: Option<(Layer, Instant)>,
    /// The clock of the animations: the last frame.
    pub now: Instant,
}

/// How far along `duration` from `start` the clock is, 0 to 1.
fn progress(start: Instant, duration: Duration, now: Instant) -> f32 {
    (now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

impl FullScreen {
    fn new(now: Instant, os: bool, up_next: bool) -> Self {
        Self {
            view: FsView::Cover,
            up_next,
            up_next_moved: None,
            over_up_next: false,
            os,
            opened: now,
            closing: None,
            moved: now,
            revealed: None,
            backdrop: Layer::Plain,
            previous: None,
            now,
        }
    }

    /// How much the player is shown: 0 while closed, 1 once open.
    pub fn shown(&self, animations: bool) -> f32 {
        if !animations {
            return if self.closing.is_some() { 0.0 } else { 1.0 };
        }
        match self.closing {
            Some(since) => 1.0 - ease_out(progress(since, OPEN, self.now)),
            None => ease_out(progress(self.opened, OPEN, self.now)),
        }
    }

    /// Open, and nothing of the window under it shows: it is drawn alone.
    pub fn covers(&self, animations: bool) -> bool {
        self.closing.is_none() && self.shown(animations) >= 1.0
    }

    /// How much the controls are shown: they fade after a while without the mouse moving.
    pub fn controls(&self, animations: bool) -> f32 {
        let idle = self.now.saturating_duration_since(self.moved);
        if idle < IDLE {
            1.0
        } else if animations {
            1.0 - progress(self.moved + IDLE, HIDE, self.now)
        } else {
            0.0
        }
    }

    /// How far "up next" has slid in: 0 hidden, 1 in place.
    pub fn up_next_shown(&self, animations: bool) -> f32 {
        let t = match self.up_next_moved {
            Some(since) if animations => ease_out(progress(since, SLIDE, self.now)),
            _ => 1.0,
        };
        if self.up_next {
            t
        } else {
            1.0 - t
        }
    }

    /// How much "up next" shows through the idle fade: while the mouse is over it, it stays.
    pub fn up_next_controls(&self, animations: bool) -> f32 {
        if self.over_up_next && self.up_next {
            1.0
        } else {
            self.controls(animations)
        }
    }

    fn show_up_next(&mut self, show: bool, now: Instant) {
        if self.up_next == show {
            return;
        }
        // Turning back halfway goes on from where it is.
        let shown = self.up_next_shown(true);
        let done = if show { shown } else { 1.0 - shown };
        self.up_next = show;
        self.up_next_moved = Some(now - SLIDE.mul_f32(1.0 - (1.0 - done).cbrt().min(1.0)));
        self.now = self.now.max(now);
        if !show {
            self.over_up_next = false;
        }
    }

    /// The backdrop fading out, and how far the new one has come over it.
    pub fn crossfade(&self, animations: bool) -> Option<(&Layer, f32)> {
        let (layer, since) = self.previous.as_ref()?;
        let t = progress(*since, CROSSFADE, self.now);
        (animations && t < 1.0).then_some((layer, t))
    }

    /// Something moves: the window redraws on every frame.
    pub fn animating(&self, animations: bool) -> bool {
        if !animations {
            return false;
        }
        let controls = self.controls(true);
        self.closing.is_some()
            || self.shown(true) < 1.0
            || self.crossfade(true).is_some()
            || self
                .up_next_moved
                .is_some_and(|since| progress(since, SLIDE, self.now) < 1.0)
            || (controls > 0.0 && controls < 1.0)
            || self
                .revealed
                .is_some_and(|(since, _)| progress(since, REVEAL, self.now) < 1.0)
    }

    /// How far the content has moved down to be centred without the controls: 0 with the
    /// controls, 1 once they are gone. It follows their fade, and glides back up when they come
    /// back.
    pub fn recentred(&self, animations: bool) -> f32 {
        if !animations {
            return if self.controls(false) > 0.0 { 0.0 } else { 1.0 };
        }
        let hiding = 1.0 - self.controls(true);
        if hiding > 0.0 {
            return ease_in_out(hiding);
        }
        match self.revealed {
            Some((since, from)) => from * (1.0 - ease_out(progress(since, REVEAL, self.now))),
            None => 0.0,
        }
    }

    /// When the clock should tick even with nothing moving: to notice that the mouse rests.
    pub fn waiting(&self) -> bool {
        self.closing.is_none() && self.controls(false) > 0.0
    }
}

impl App {
    pub(super) fn on_full_screen(&mut self, msg: FsMsg) -> Task<Message> {
        let now = Instant::now();
        match msg {
            FsMsg::Open(os) => self.open_full_screen(os),
            FsMsg::Close => self.close_full_screen(true),
            FsMsg::Toggle => match &self.full_screen {
                Some(fs) if fs.closing.is_none() => self.close_full_screen(true),
                _ => self.open_full_screen(true),
            },
            FsMsg::ToggleOs => {
                let Some(fs) = &mut self.full_screen else {
                    return Task::none();
                };
                fs.os = !fs.os;
                let os = fs.os;
                self.window_mode(os)
            }
            FsMsg::View(view) => {
                if let Some(fs) = &mut self.full_screen {
                    fs.view = view;
                }
                self.fetch_lyrics()
            }
            FsMsg::ToggleUpNext => {
                let show = !self.full_screen.as_ref().is_some_and(|fs| fs.up_next);
                self.show_up_next(show, now);
                Task::none()
            }
            FsMsg::UpNext(show) => {
                self.show_up_next(show, now);
                Task::none()
            }
            FsMsg::OverUpNext(over) => {
                if let Some(fs) = &mut self.full_screen {
                    fs.over_up_next = over && fs.up_next;
                }
                Task::none()
            }
            FsMsg::Motion => {
                if let Some(fs) = &mut self.full_screen {
                    // Coming back from hidden (or from half-way down): glide up from there.
                    fs.now = now;
                    let down = fs.recentred(self.settings.appearance.animations);
                    if down > 0.0 {
                        fs.revealed = Some((now, down));
                    }
                    fs.moved = now;
                    fs.now = now;
                }
                Task::none()
            }
            FsMsg::Backdrop(md5, handle) => {
                self.backdrops.insert(md5, handle);
                self.refresh_backdrop()
            }
        }
    }

    /// Shows or hides "up next", and remembers it for the next time the player opens.
    fn show_up_next(&mut self, show: bool, now: Instant) {
        self.up_next_open = show;
        if let Some(fs) = &mut self.full_screen {
            fs.show_up_next(show, now);
        }
    }

    /// Esc: hides "up next" when it is shown, else leaves the player.
    pub(super) fn full_screen_escape(&mut self) -> Task<Message> {
        match &self.full_screen {
            Some(fs) if fs.closing.is_none() && fs.up_next => {
                self.update(Message::FullScreen(FsMsg::UpNext(false)))
            }
            _ => self.update(Message::FullScreen(FsMsg::Close)),
        }
    }

    fn open_full_screen(&mut self, os: bool) -> Task<Message> {
        let now = Instant::now();
        let mut fs = FullScreen::new(now, os, self.up_next_open);
        match self.full_screen.take() {
            // Already open: only the window can still change.
            Some(mut open) if open.closing.is_none() => {
                let fill = os && !open.os;
                open.os |= os;
                self.full_screen = Some(open);
                return if fill {
                    self.window_mode(true)
                } else {
                    Task::none()
                };
            }
            // Closing still: comes back from where it was.
            Some(old) => {
                let shown = old.shown(self.settings.appearance.animations);
                fs.opened = now - OPEN.mul_f32(1.0 - (1.0 - shown).cbrt().min(1.0));
                fs.backdrop = old.backdrop;
                fs.view = old.view;
                fs.up_next_moved = old.up_next_moved;
            }
            None => {}
        }
        self.full_screen = Some(fs);
        let mode = if os {
            self.window_mode(true)
        } else {
            Task::none()
        };
        Task::batch([mode, self.refresh_backdrop(), self.fetch_lyrics()])
    }

    /// Closes the player; `back` = to the page under it, whose scroll comes back where it was
    /// (the page was not drawn meanwhile, and forgot it).
    fn close_full_screen(&mut self, back: bool) -> Task<Message> {
        let animations = self.settings.appearance.animations;
        let Some(fs) = &mut self.full_screen else {
            return Task::none();
        };
        let os = std::mem::take(&mut fs.os);
        if animations {
            let now = Instant::now();
            fs.now = now;
            fs.closing.get_or_insert(now);
        } else {
            self.full_screen = None;
        }
        let window = if os {
            self.window_mode(false)
        } else {
            Task::none()
        };
        if !back {
            return window;
        }
        let scroll = operation::scroll_to(
            MAIN_SCROLL,
            operation::AbsoluteOffset {
                x: None,
                y: Some(self.scroll),
            },
        );
        Task::batch([window, scroll])
    }

    /// Navigating somewhere leaves the player.
    pub(super) fn leave_full_screen(&mut self) -> Task<Message> {
        match &self.full_screen {
            Some(fs) if fs.closing.is_none() => self.close_full_screen(false),
            _ => Task::none(),
        }
    }

    fn window_mode(&self, full: bool) -> Task<Message> {
        let Some(main) = self.main_window else {
            return Task::none();
        };
        window::set_mode(
            main,
            if full {
                window::Mode::Fullscreen
            } else {
                window::Mode::Windowed
            },
        )
    }

    /// Moves the animation clock; a closed player goes once it has faded out.
    pub(super) fn full_screen_tick(&mut self, now: Instant) {
        let animations = self.settings.appearance.animations;
        if let Some(fs) = &mut self.full_screen {
            fs.now = fs.now.max(now);
            if fs.closing.is_some() && fs.shown(animations) <= 0.0 {
                self.full_screen = None;
            } else if fs.crossfade(animations).is_none() {
                fs.previous = None;
            }
        }
    }

    /// Shows the current cover's backdrop (crossfading from the last one), and has it made
    /// when it is missing.
    pub(super) fn refresh_backdrop(&mut self) -> Task<Message> {
        let animations = self.settings.appearance.animations;
        let Some(fs) = &mut self.full_screen else {
            return Task::none();
        };
        let cover = self.playback.track.as_ref().map(|t| &t.album.cover);
        let wanted = match cover {
            None => Layer::Plain,
            Some(cover) => match self.backdrops.get(&cover.md5) {
                Some(handle) => Layer::Blur(cover.md5.clone(), handle.clone()),
                None => self.images.color(cover).map_or(Layer::Plain, Layer::Tint),
            },
        };
        if !wanted.same(&fs.backdrop) {
            let now = Instant::now();
            let old = std::mem::replace(&mut fs.backdrop, wanted);
            // Opening, there is nothing to fade from.
            let opening = fs.closing.is_none() && fs.shown(animations) < 1.0;
            fs.previous = (animations && !opening).then_some((old, now));
            fs.now = fs.now.max(now);
        }
        let Some(cover) = cover else {
            return Task::none();
        };
        let Some((handle, _)) = self.images.get(cover, Detail::Full) else {
            // On its way since the track changed; this runs again when it comes.
            return self.images.want(&self.backend, cover, Detail::Full);
        };
        if !self.backdrops.start(&cover.md5) {
            return Task::none();
        }
        let md5 = cover.md5.clone();
        Task::perform(backdrop::make(handle.clone()), move |made| {
            Message::FullScreen(FsMsg::Backdrop(md5.clone(), made))
        })
    }

    /// The tracks after the current one, with their place in the queue.
    pub fn up_next(&self, count: usize) -> impl Iterator<Item = (usize, &Track)> {
        let start = self.playback.index.map_or(0, |i| i + 1);
        self.playback
            .queue
            .iter()
            .enumerate()
            .skip(start)
            .take(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The controls go: the cover and title come down to the centre with their fade, and glide
    /// back up, from where they were, when the mouse moves.
    #[test]
    fn the_content_is_recentred_without_the_controls() {
        let start = Instant::now();
        let mut fs = FullScreen::new(start, false, false);
        assert_eq!(fs.recentred(true), 0.0);
        fs.now = start + IDLE + HIDE / 2;
        let half = fs.recentred(true);
        assert!(half > 0.0 && half < 1.0, "{half}");
        fs.now = start + IDLE + HIDE;
        assert_eq!(fs.recentred(true), 1.0);
        assert_eq!(fs.recentred(false), 1.0);
        assert!(!fs.animating(true), "nothing moves once centred");

        // The mouse moves: back up, starting from the bottom, done after REVEAL.
        let moved = fs.now;
        fs.revealed = Some((moved, fs.recentred(true)));
        fs.moved = moved;
        assert_eq!(fs.recentred(true), 1.0);
        assert!(fs.animating(true));
        fs.now = moved + REVEAL / 2;
        let rising = fs.recentred(true);
        assert!(rising > 0.0 && rising < 1.0, "{rising}");
        fs.now = moved + REVEAL;
        assert_eq!(fs.recentred(true), 0.0);
        assert_eq!(fs.recentred(false), 0.0);
    }
}
