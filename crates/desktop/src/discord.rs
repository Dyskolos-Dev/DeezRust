//! Discord Rich Presence: a "Listening to …" activity with a progress bar.
//!
//! [`DiscordPresence`] owns a background thread. The app only calls [`DiscordPresence::update`]
//! (as often as it likes: every second is fine) and [`DiscordPresence::set_enabled`]; the thread
//!
//! - connects lazily, and reconnects quietly (every few seconds) when Discord starts later or
//!   restarts; nothing blocks or panics when Discord is not running;
//! - coalesces updates and sends at most one activity per [`MIN_UPDATE_INTERVAL`] (Discord
//!   rate-limits at about one update per 15 s), always the latest state;
//! - skips updates that would not change what Discord shows (same track and state, progress bar
//!   still on time), so a position tick every second costs nothing;
//! - clears the activity and disconnects when disabled.
//!
//! What is shown is decided by [`build_presence`], a pure function (tested without Discord).

use crate::NowPlaying;
use discord_rich_presence::activity::{
    Activity, ActivityType, Assets, Button, StatusDisplayType, Timestamps,
};
use discord_rich_presence::{DiscordIpc, DiscordIpcClient};
use dz_core::settings::Discord;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Discord application id.
///
/// **TODO (the person, not code):** create an application on <https://discord.com/developers/applications>
/// (its name is what Discord shows after "Listening to", e.g. "Deezer"), copy its *Application ID*
/// and put it here. While this is still the placeholder, Rich Presence stays idle and logs a warning.
pub const DISCORD_APP_ID: &str = "000000000000000000";

/// Discord accepts about one activity update per 15 seconds.
pub const MIN_UPDATE_INTERVAL: Duration = Duration::from_secs(15);

/// How long to wait before trying to reach Discord again after a failure.
const RECONNECT_INTERVAL: Duration = Duration::from_secs(5);

/// Cover size requested from Deezer's CDN.
const COVER_SIZE: u32 = 512;

/// Longest text Discord accepts in `details` / `state` / image tooltips.
const MAX_TEXT_CHARS: usize = 128;

/// Allowed drift of the progress bar before an update is worth sending.
const TIMESTAMP_TOLERANCE_MS: i64 = 2_000;

pub fn app_id_configured() -> bool {
    DISCORD_APP_ID != "000000000000000000" && !DISCORD_APP_ID.is_empty()
}

// ---------------------------------------------------------------------------------------------
// Payload (pure)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceButton {
    pub label: String,
    pub url: String,
}

/// Everything Discord will show, as plain data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presence {
    /// First line: the title.
    pub details: String,
    /// Second line: the artists (marked when paused).
    pub state: String,
    pub large_image: Option<String>,
    /// Tooltip of the cover: the album.
    pub large_text: Option<String>,
    /// Unix ms when the track started (position 0, shifted by the current position).
    /// `None` when paused: Discord then shows no running timer.
    pub start_ms: Option<i64>,
    /// Unix ms when the track ends; with `start_ms` it makes Discord draw the progress bar.
    pub end_ms: Option<i64>,
    pub buttons: Vec<PresenceButton>,
    pub paused: bool,
}

impl Presence {
    /// True when sending `other` after `self` would not change what Discord displays:
    /// same texts, image, buttons and state, and a progress bar that is still within
    /// [`TIMESTAMP_TOLERANCE_MS`] of where it should be.
    pub fn is_equivalent(&self, other: &Presence) -> bool {
        fn close(a: Option<i64>, b: Option<i64>) -> bool {
            match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => (a - b).abs() <= TIMESTAMP_TOLERANCE_MS,
                _ => false,
            }
        }
        self.details == other.details
            && self.state == other.state
            && self.large_image == other.large_image
            && self.large_text == other.large_text
            && self.buttons == other.buttons
            && self.paused == other.paused
            && close(self.start_ms, other.start_ms)
            && close(self.end_ms, other.end_ms)
    }
}

/// Clamp a text to what Discord accepts: 2 to 128 characters.
fn fit(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = if text.chars().count() > MAX_TEXT_CHARS {
        let mut cut: String = text.chars().take(MAX_TEXT_CHARS - 1).collect();
        cut.push('…');
        cut
    } else {
        text
    };
    // Discord rejects a field shorter than 2 characters.
    while out.chars().count() < 2 {
        out.push('\u{00A0}');
    }
    out
}

/// Decide what Discord should show for `now` under `settings`; `None` = show nothing.
///
/// - paused and `show_when_paused` off: nothing;
/// - playing: title / artists / album, a progress bar (start + end timestamps), cover when
///   `show_cover`, a "Listen on Deezer" button when `show_buttons`;
/// - paused and `show_when_paused` on: same, but marked paused and without timestamps.
///
/// `now_unix_ms` is the current wall-clock time, in Unix milliseconds.
pub fn build_presence(now: &NowPlaying, settings: &Discord, now_unix_ms: i64) -> Option<Presence> {
    if !now.playing && !settings.show_when_paused {
        return None;
    }
    let track = &now.track;

    let mut title = track.title.clone();
    if let Some(version) = track.version.as_deref().filter(|v| !v.trim().is_empty()) {
        title = format!("{title} ({})", version.trim());
    }
    let artists = track.artist_names();
    let artists = if artists.is_empty() {
        track.album.title.clone()
    } else {
        artists
    };
    let state = match (now.playing, artists.is_empty()) {
        (true, false) => artists,
        (true, true) => "Deezer".to_string(),
        (false, false) => format!("{artists} (paused)"),
        (false, true) => "Paused".to_string(),
    };

    let large_image = settings
        .show_cover
        .then(|| track.album.cover.url(COVER_SIZE))
        .flatten();
    let large_text = large_image.as_ref().map(|_| {
        if track.album.title.is_empty() {
            "Deezer".to_string()
        } else {
            fit(&track.album.title)
        }
    });

    let (start_ms, end_ms) = if now.playing {
        let duration = now.duration_ms();
        let position = if duration > 0 {
            now.position_ms.min(duration)
        } else {
            now.position_ms
        };
        let start = now_unix_ms - position as i64;
        let end = (duration > 0).then(|| start + duration as i64);
        (Some(start), end)
    } else {
        (None, None)
    };

    let buttons = if settings.show_buttons && track.id != 0 {
        vec![PresenceButton {
            label: "Listen on Deezer".to_string(),
            url: format!("https://www.deezer.com/track/{}", track.id),
        }]
    } else {
        Vec::new()
    };

    Some(Presence {
        details: fit(&title),
        state: fit(&state),
        large_image,
        large_text,
        start_ms,
        end_ms,
        buttons,
        paused: !now.playing,
    })
}

fn to_activity(p: &Presence) -> Activity<'_> {
    let mut activity = Activity::new()
        .activity_type(ActivityType::Listening)
        // Member list reads "Listening to <artist>".
        .status_display_type(StatusDisplayType::State)
        .details(p.details.as_str())
        .state(p.state.as_str());
    if let Some(image) = &p.large_image {
        let mut assets = Assets::new().large_image(image.as_str());
        if let Some(text) = &p.large_text {
            assets = assets.large_text(text.as_str());
        }
        activity = activity.assets(assets);
    }
    if p.start_ms.is_some() || p.end_ms.is_some() {
        let mut ts = Timestamps::new();
        if let Some(start) = p.start_ms {
            ts = ts.start(start);
        }
        if let Some(end) = p.end_ms {
            ts = ts.end(end);
        }
        activity = activity.timestamps(ts);
    }
    if !p.buttons.is_empty() {
        activity = activity.buttons(
            p.buttons
                .iter()
                .map(|b| Button::new(b.label.as_str(), b.url.as_str()))
                .collect(),
        );
    }
    activity
}

// ---------------------------------------------------------------------------------------------
// Throttle (pure)
// ---------------------------------------------------------------------------------------------

/// Minimum spacing between two sends. The caller passes the clock, so it is testable.
#[derive(Debug, Clone)]
pub struct Throttle {
    min_interval: Duration,
    last_sent: Option<Instant>,
}

impl Throttle {
    pub fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            last_sent: None,
        }
    }

    /// How long to wait before the next send is allowed (zero = now).
    pub fn wait(&self, now: Instant) -> Duration {
        match self.last_sent {
            None => Duration::ZERO,
            Some(last) => self
                .min_interval
                .saturating_sub(now.saturating_duration_since(last)),
        }
    }

    pub fn record_sent(&mut self, now: Instant) {
        self.last_sent = Some(now);
    }
}

// ---------------------------------------------------------------------------------------------
// Worker (state machine, independent of the transport)
// ---------------------------------------------------------------------------------------------

/// The part of the Discord client the worker needs; faked in tests.
trait Sink {
    fn connect(&mut self) -> Result<(), String>;
    fn set(&mut self, presence: &Presence) -> Result<(), String>;
    fn clear(&mut self) -> Result<(), String>;
    fn close(&mut self);
}

struct IpcSink {
    client: Option<DiscordIpcClient>,
}

impl Sink for IpcSink {
    fn connect(&mut self) -> Result<(), String> {
        let mut client = DiscordIpcClient::new(DISCORD_APP_ID);
        client.connect().map_err(|e| e.to_string())?;
        self.client = Some(client);
        Ok(())
    }

    fn set(&mut self, presence: &Presence) -> Result<(), String> {
        let client = self.client.as_mut().ok_or("not connected")?;
        client
            .set_activity(to_activity(presence))
            .map_err(|e| e.to_string())
    }

    fn clear(&mut self) -> Result<(), String> {
        let client = self.client.as_mut().ok_or("not connected")?;
        client.clear_activity().map_err(|e| e.to_string())
    }

    fn close(&mut self) {
        if let Some(mut client) = self.client.take() {
            let _ = client.close();
        }
    }
}

/// Nothing to do until a command arrives.
const IDLE: Duration = Duration::from_secs(60);

struct Worker<S: Sink> {
    sink: S,
    enabled: bool,
    settings: Discord,
    now_playing: Option<NowPlaying>,
    /// When `now_playing` was received, to move the position forward while playing.
    received_at: Instant,
    connected: bool,
    last_sent: Option<Presence>,
    throttle: Throttle,
    retry_at: Option<Instant>,
    /// The wanted state changed since the last successful send.
    dirty: bool,
    warned_app_id: bool,
    /// Test hook: pretend the application id is set.
    app_id_ok: bool,
}

impl<S: Sink> Worker<S> {
    fn new(sink: S, settings: Discord, now: Instant) -> Self {
        Self {
            sink,
            enabled: settings.enabled,
            settings,
            now_playing: None,
            received_at: now,
            connected: false,
            last_sent: None,
            throttle: Throttle::new(MIN_UPDATE_INTERVAL),
            retry_at: None,
            dirty: true,
            warned_app_id: false,
            app_id_ok: app_id_configured(),
        }
    }

    fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if enabled {
            self.dirty = true;
            self.retry_at = None;
        } else {
            self.disconnect(true);
        }
    }

    /// Drop the connection; `clear` first when it is a deliberate shutdown of the activity.
    fn disconnect(&mut self, clear: bool) {
        if self.connected {
            if clear {
                let _ = self.sink.clear();
            }
            self.sink.close();
        }
        self.connected = false;
        self.last_sent = None;
    }

    fn handle(&mut self, cmd: Command, now: Instant) {
        match cmd {
            Command::SetEnabled(enabled) => self.set_enabled(enabled),
            Command::SetSettings(settings) => {
                let enabled = settings.enabled;
                self.settings = settings;
                self.dirty = true;
                self.set_enabled(enabled);
            }
            Command::Update(np) => {
                self.now_playing = Some(*np);
                self.received_at = now;
                self.dirty = true;
            }
            Command::Clear => {
                self.now_playing = None;
                self.dirty = true;
            }
            Command::Shutdown => self.disconnect(true),
        }
    }

    fn desired(&self, now: Instant, now_unix_ms: i64) -> Option<Presence> {
        let mut np = self.now_playing.clone()?;
        if np.playing {
            np.position_ms += now.saturating_duration_since(self.received_at).as_millis() as u64;
        }
        build_presence(&np, &self.settings, now_unix_ms)
    }

    /// Do whatever is due; returns how long the thread may sleep before the next call
    /// (a new command wakes it earlier).
    fn tick(&mut self, now: Instant, now_unix_ms: i64) -> Duration {
        if !self.enabled || !self.dirty {
            return IDLE;
        }
        let Some(desired) = self.desired(now, now_unix_ms) else {
            // Nothing to show (stopped, or paused with "show when paused" off).
            if self.connected && self.last_sent.is_some() {
                if self.sink.clear().is_err() {
                    self.disconnect(false);
                } else {
                    self.last_sent = None;
                }
            }
            self.dirty = false;
            return IDLE;
        };
        if let Some(last) = &self.last_sent {
            if last.is_equivalent(&desired) {
                self.dirty = false;
                return IDLE;
            }
        }

        if !self.app_id_ok {
            if !self.warned_app_id {
                tracing::warn!("Discord Rich Presence disabled: DISCORD_APP_ID is not set");
                self.warned_app_id = true;
            }
            self.dirty = false;
            return IDLE;
        }

        if !self.connected {
            if let Some(retry_at) = self.retry_at {
                if retry_at > now {
                    return retry_at - now;
                }
            }
            match self.sink.connect() {
                Ok(()) => {
                    self.connected = true;
                    self.retry_at = None;
                }
                Err(e) => {
                    tracing::debug!("Discord not reachable: {e}");
                    self.retry_at = Some(now + RECONNECT_INTERVAL);
                    return RECONNECT_INTERVAL;
                }
            }
        }

        let wait = self.throttle.wait(now);
        if !wait.is_zero() {
            return wait;
        }
        match self.sink.set(&desired) {
            Ok(()) => {
                self.throttle.record_sent(now);
                self.last_sent = Some(desired);
                self.dirty = false;
                IDLE
            }
            Err(e) => {
                // Discord went away or restarted: reconnect and resend.
                tracing::debug!("Discord update failed, will reconnect: {e}");
                self.disconnect(false);
                self.retry_at = Some(now + RECONNECT_INTERVAL);
                RECONNECT_INTERVAL
            }
        }
    }
}

enum Command {
    SetEnabled(bool),
    SetSettings(Discord),
    Update(Box<NowPlaying>),
    Clear,
    Shutdown,
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------
// Public service
// ---------------------------------------------------------------------------------------------

/// Handle to the Rich Presence thread. Cheap to keep around; dropping it clears the activity.
pub struct DiscordPresence {
    tx: Sender<Command>,
}

impl DiscordPresence {
    /// Start the service thread. It connects only once there is something to show,
    /// and only when `settings.enabled`.
    pub fn spawn(settings: &Discord) -> Self {
        let (tx, rx) = mpsc::channel::<Command>();
        let settings = settings.clone();
        let spawned = std::thread::Builder::new()
            .name("dz-discord".into())
            .spawn(move || {
                let mut worker = Worker::new(IpcSink { client: None }, settings, Instant::now());
                loop {
                    let wait = worker.tick(Instant::now(), unix_ms());
                    match rx.recv_timeout(wait) {
                        Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                            worker.handle(Command::Shutdown, Instant::now());
                            break;
                        }
                        Ok(cmd) => worker.handle(cmd, Instant::now()),
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("could not start the Discord thread: {e}");
        }
        Self { tx }
    }

    /// Switch Rich Presence on or off, live. Off clears the activity and disconnects.
    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(Command::SetEnabled(enabled));
    }

    /// Apply new display settings (and `enabled`) live.
    pub fn set_settings(&self, settings: &Discord) {
        let _ = self.tx.send(Command::SetSettings(settings.clone()));
    }

    /// The current track / state. Call on every track change, play/pause and seek, and
    /// optionally on position ticks: redundant updates are dropped, the rest are coalesced.
    pub fn update(&self, now_playing: NowPlaying) {
        let _ = self.tx.send(Command::Update(Box::new(now_playing)));
    }

    /// Nothing is playing any more (queue ended, stopped): remove the activity.
    pub fn clear(&self) {
        let _ = self.tx.send(Command::Clear);
    }
}

impl Drop for DiscordPresence {
    fn drop(&mut self) {
        // The thread clears the activity and exits; do not wait for it (it must never block us).
        let _ = self.tx.send(Command::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dz_core::{AlbumRef, ArtistRef, Picture, Track};

    const NOW_MS: i64 = 1_700_000_000_000;

    fn track() -> Track {
        Track {
            id: 3135556,
            title: "Harder, Better, Faster, Stronger".into(),
            artists: vec![
                ArtistRef {
                    id: 27,
                    name: "Daft Punk".into(),
                    ..Default::default()
                },
                ArtistRef {
                    id: 28,
                    name: "Guest".into(),
                    ..Default::default()
                },
            ],
            album: AlbumRef {
                id: 302127,
                title: "Discovery".into(),
                cover: Picture {
                    md5: "2e018122cb56986277102d2041a592c8".into(),
                    kind: "cover".into(),
                },
            },
            duration_secs: 224,
            ..Default::default()
        }
    }

    fn np(playing: bool, position_ms: u64) -> NowPlaying {
        NowPlaying {
            track: track(),
            position_ms,
            playing,
        }
    }

    fn settings() -> Discord {
        Discord::default()
    }

    #[test]
    fn playing_shows_text_cover_timestamps_and_button() {
        let p = build_presence(&np(true, 30_000), &settings(), NOW_MS).unwrap();
        assert_eq!(p.details, "Harder, Better, Faster, Stronger");
        assert_eq!(p.state, "Daft Punk, Guest");
        assert_eq!(
            p.large_image.as_deref(),
            Some(
                "https://e-cdns-images.dzcdn.net/images/cover/2e018122cb56986277102d2041a592c8/512x512-000000-80-0-0.jpg"
            )
        );
        assert_eq!(p.large_text.as_deref(), Some("Discovery"));
        assert_eq!(p.start_ms, Some(NOW_MS - 30_000));
        assert_eq!(p.end_ms, Some(NOW_MS - 30_000 + 224_000));
        assert_eq!(
            p.buttons,
            vec![PresenceButton {
                label: "Listen on Deezer".into(),
                url: "https://www.deezer.com/track/3135556".into()
            }]
        );
        assert!(!p.paused);
    }

    #[test]
    fn paused_is_hidden_unless_asked() {
        let mut s = settings();
        s.show_when_paused = false;
        assert_eq!(build_presence(&np(false, 1_000), &s, NOW_MS), None);

        s.show_when_paused = true;
        let p = build_presence(&np(false, 1_000), &s, NOW_MS).unwrap();
        assert!(p.paused);
        assert_eq!(p.state, "Daft Punk, Guest (paused)");
        assert_eq!((p.start_ms, p.end_ms), (None, None));
    }

    #[test]
    fn cover_and_buttons_follow_settings() {
        let mut s = settings();
        s.show_cover = false;
        s.show_buttons = false;
        let p = build_presence(&np(true, 0), &s, NOW_MS).unwrap();
        assert_eq!(p.large_image, None);
        assert_eq!(p.large_text, None);
        assert!(p.buttons.is_empty());
    }

    #[test]
    fn no_button_without_a_real_track_id_and_no_cover_without_md5() {
        let mut n = np(true, 0);
        n.track.id = 0;
        n.track.album.cover = Picture::default();
        let p = build_presence(&n, &settings(), NOW_MS).unwrap();
        assert!(p.buttons.is_empty());
        assert_eq!(p.large_image, None);
    }

    #[test]
    fn position_is_clamped_and_unknown_duration_has_no_end() {
        let p = build_presence(&np(true, 999_999_000), &settings(), NOW_MS).unwrap();
        assert_eq!(p.start_ms, Some(NOW_MS - 224_000));
        assert_eq!(p.end_ms, Some(NOW_MS));

        let mut n = np(true, 5_000);
        n.track.duration_secs = 0;
        let p = build_presence(&n, &settings(), NOW_MS).unwrap();
        assert_eq!(p.start_ms, Some(NOW_MS - 5_000));
        assert_eq!(p.end_ms, None);
    }

    #[test]
    fn texts_respect_discord_limits() {
        let mut n = np(true, 0);
        n.track.title = "x".repeat(300);
        n.track.artists.clear();
        n.track.album.title = "A".into();
        let p = build_presence(&n, &settings(), NOW_MS).unwrap();
        assert_eq!(p.details.chars().count(), MAX_TEXT_CHARS);
        assert!(p.details.ends_with('…'));
        // One-character text is padded to the 2 characters Discord requires.
        assert_eq!(p.state.chars().count(), 2);
    }

    #[test]
    fn version_is_appended_to_the_title() {
        let mut n = np(true, 0);
        n.track.version = Some("Remastered 2021".into());
        let p = build_presence(&n, &settings(), NOW_MS).unwrap();
        assert_eq!(
            p.details,
            "Harder, Better, Faster, Stronger (Remastered 2021)"
        );
    }

    #[test]
    fn equivalence_ignores_small_progress_drift_only() {
        let a = build_presence(&np(true, 30_000), &settings(), NOW_MS).unwrap();
        let drift = build_presence(&np(true, 30_000), &settings(), NOW_MS + 1_000).unwrap();
        assert!(a.is_equivalent(&drift));
        let seek = build_presence(&np(true, 90_000), &settings(), NOW_MS).unwrap();
        assert!(!a.is_equivalent(&seek));
        let paused = build_presence(
            &np(false, 30_000),
            &Discord {
                show_when_paused: true,
                ..settings()
            },
            NOW_MS,
        )
        .unwrap();
        assert!(!a.is_equivalent(&paused));
    }

    #[test]
    fn throttle_spaces_sends() {
        let t0 = Instant::now();
        let mut t = Throttle::new(Duration::from_secs(15));
        assert_eq!(t.wait(t0), Duration::ZERO);
        t.record_sent(t0);
        assert_eq!(t.wait(t0 + Duration::from_secs(4)), Duration::from_secs(11));
        assert_eq!(t.wait(t0 + Duration::from_secs(15)), Duration::ZERO);
        assert_eq!(t.wait(t0 + Duration::from_secs(60)), Duration::ZERO);
    }

    // --- worker, with a fake Discord ---

    #[derive(Default)]
    struct Fake {
        log: Vec<String>,
        discord_running: bool,
    }

    impl Sink for Fake {
        fn connect(&mut self) -> Result<(), String> {
            if self.discord_running {
                self.log.push("connect".into());
                Ok(())
            } else {
                Err("no discord".into())
            }
        }
        fn set(&mut self, p: &Presence) -> Result<(), String> {
            if !self.discord_running {
                return Err("closed".into());
            }
            self.log.push(format!("set {}", p.details));
            Ok(())
        }
        fn clear(&mut self) -> Result<(), String> {
            self.log.push("clear".into());
            Ok(())
        }
        fn close(&mut self) {
            self.log.push("close".into());
        }
    }

    fn worker(running: bool, t0: Instant) -> Worker<Fake> {
        let mut w = Worker::new(
            Fake {
                log: vec![],
                discord_running: running,
            },
            settings(),
            t0,
        );
        w.app_id_ok = true;
        w
    }

    #[test]
    fn worker_sends_then_coalesces_within_the_interval() {
        let t0 = Instant::now();
        let mut w = worker(true, t0);
        w.handle(Command::Update(Box::new(np(true, 0))), t0);
        assert_eq!(w.tick(t0, NOW_MS), IDLE);
        assert_eq!(
            w.sink.log,
            ["connect", "set Harder, Better, Faster, Stronger"]
        );

        // Next track 3 s later: held back, then sent once, with the latest state only.
        let t1 = t0 + Duration::from_secs(3);
        let mut n = np(true, 0);
        n.track.title = "One More Time".into();
        w.handle(Command::Update(Box::new(n.clone())), t1);
        n.track.title = "Aerodynamic".into();
        w.handle(Command::Update(Box::new(n)), t1);
        assert_eq!(w.tick(t1, NOW_MS), Duration::from_secs(12));
        assert_eq!(w.sink.log.len(), 2);
        assert_eq!(w.tick(t0 + MIN_UPDATE_INTERVAL, NOW_MS), IDLE);
        assert_eq!(w.sink.log.last().unwrap(), "set Aerodynamic");
        assert_eq!(w.sink.log.len(), 3);
    }

    #[test]
    fn worker_skips_redundant_position_ticks() {
        let t0 = Instant::now();
        let mut w = worker(true, t0);
        w.handle(Command::Update(Box::new(np(true, 0))), t0);
        w.tick(t0, NOW_MS);
        for s in 1..=5u64 {
            let t = t0 + Duration::from_secs(s);
            w.handle(Command::Update(Box::new(np(true, s * 1000))), t);
            assert_eq!(w.tick(t, NOW_MS + (s * 1000) as i64), IDLE);
        }
        assert_eq!(w.sink.log.len(), 2, "{:?}", w.sink.log);
    }

    #[test]
    fn worker_clears_on_pause_when_hidden_and_never_connects_when_nothing_to_show() {
        let t0 = Instant::now();
        let mut w = worker(true, t0);
        w.handle(Command::Update(Box::new(np(false, 0))), t0);
        w.tick(t0, NOW_MS);
        assert!(w.sink.log.is_empty(), "no connection for a paused track");

        w.handle(Command::Update(Box::new(np(true, 0))), t0);
        w.tick(t0, NOW_MS);
        w.handle(
            Command::Update(Box::new(np(false, 4_000))),
            t0 + Duration::from_secs(4),
        );
        w.tick(t0 + Duration::from_secs(4), NOW_MS);
        assert_eq!(w.sink.log.last().unwrap(), "clear");
    }

    #[test]
    fn worker_disable_clears_and_disconnects_and_enable_resumes() {
        let t0 = Instant::now();
        let mut w = worker(true, t0);
        w.handle(Command::Update(Box::new(np(true, 0))), t0);
        w.tick(t0, NOW_MS);
        w.handle(Command::SetEnabled(false), t0);
        assert_eq!(&w.sink.log[2..], ["clear", "close"]);
        // Updates while disabled do nothing.
        w.handle(Command::Update(Box::new(np(true, 1_000))), t0);
        w.tick(t0, NOW_MS);
        assert_eq!(w.sink.log.len(), 4);
        // Re-enabled: reconnects and shows the current track again (after the throttle).
        w.handle(Command::SetEnabled(true), t0);
        let t1 = t0 + MIN_UPDATE_INTERVAL;
        w.tick(t1, NOW_MS);
        assert_eq!(
            &w.sink.log[4..],
            ["connect", "set Harder, Better, Faster, Stronger"]
        );
    }

    #[test]
    fn worker_retries_quietly_until_discord_starts() {
        let t0 = Instant::now();
        let mut w = worker(false, t0);
        w.handle(Command::Update(Box::new(np(true, 0))), t0);
        assert_eq!(w.tick(t0, NOW_MS), RECONNECT_INTERVAL);
        // Too early: does not even try.
        assert_eq!(
            w.tick(t0 + Duration::from_secs(2), NOW_MS),
            Duration::from_secs(3)
        );
        w.sink.discord_running = true;
        let t1 = t0 + RECONNECT_INTERVAL;
        assert_eq!(w.tick(t1, NOW_MS), IDLE);
        assert_eq!(w.sink.log[0], "connect");
        assert!(w.sink.log[1].starts_with("set "));
    }

    #[test]
    fn worker_reconnects_when_discord_restarts() {
        let t0 = Instant::now();
        let mut w = worker(true, t0);
        w.handle(Command::Update(Box::new(np(true, 0))), t0);
        w.tick(t0, NOW_MS);

        // Discord quits: the next real change fails to send and schedules a reconnect.
        w.sink.discord_running = false;
        let t1 = t0 + MIN_UPDATE_INTERVAL;
        w.handle(Command::Update(Box::new(np(true, 90_000))), t1);
        assert_eq!(w.tick(t1, NOW_MS), RECONNECT_INTERVAL);
        assert!(!w.connected);

        // Discord is back.
        w.sink.discord_running = true;
        let t2 = t1 + RECONNECT_INTERVAL;
        assert_eq!(w.tick(t2, NOW_MS), IDLE);
        assert!(w.connected);
        assert!(w.sink.log.last().unwrap().starts_with("set "));
    }

    #[test]
    fn worker_stays_idle_without_an_application_id() {
        let t0 = Instant::now();
        let mut w = worker(true, t0);
        w.app_id_ok = false;
        w.handle(Command::Update(Box::new(np(true, 0))), t0);
        assert_eq!(w.tick(t0, NOW_MS), IDLE);
        assert!(w.sink.log.is_empty());
    }
}
