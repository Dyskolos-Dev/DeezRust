//! MPRIS (<https://specifications.freedesktop.org/mpris-spec/latest/>): the player the desktop's
//! media widget, the media keys, KDE Connect and `playerctl` see.
//!
//! [`MediaControls`] only posts what changed to the `dz-mpris` thread, which owns the connection;
//! what the desktop asks for comes in on zbus's own thread and leaves as [`DesktopEvent`]s.

use super::{display_title, MediaConfig, MediaError};
use crate::{DesktopEvent, EventSender, NowPlaying, DESKTOP_ID};
use dz_core::Track;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use zbus::blocking::Connection;
use zbus::fdo;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, Value};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// What clients work out from the last position they were told may drift this far; past it they
/// are told again (`Seeked`).
const DRIFT_US: i64 = 500_000;

enum Command {
    /// What plays, and when the app said so (the position is that of then).
    Now(Box<NowPlaying>, Instant),
    Playback {
        playing: bool,
        position_ms: u64,
        at: Instant,
    },
    Clear,
}

pub struct MediaControls {
    /// Dropping it ends the thread, which takes the player off the bus.
    tx: Sender<Command>,
}

impl MediaControls {
    /// Never waits for D-Bus: without a session bus the player is just not there (logged).
    pub fn new(config: MediaConfig, events: EventSender) -> Result<Self, MediaError> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("dz-mpris".into())
            .spawn(move || {
                if let Err(e) = run(&config, events, &rx) {
                    tracing::warn!("no media controls (MPRIS): {e}");
                }
            })
            .map_err(|e| MediaError::Platform(e.to_string()))?;
        Ok(Self { tx })
    }

    /// Publish the current track and its playback state and position. Call on track change,
    /// play/pause and seek.
    pub fn set_now_playing(&mut self, np: &NowPlaying) {
        self.send(Command::Now(Box::new(np.clone()), Instant::now()));
    }

    /// Update only the play/pause state and position of the current track.
    pub fn set_playback(&mut self, playing: bool, position_ms: u64) {
        self.send(Command::Playback {
            playing,
            position_ms,
            at: Instant::now(),
        });
    }

    /// Nothing is playing any more.
    pub fn clear(&mut self) {
        self.send(Command::Clear);
    }

    fn send(&self, command: Command) {
        // The thread is gone when there is no bus; it said so.
        let _ = self.tx.send(command);
    }
}

fn run(config: &MediaConfig, events: EventSender, rx: &Receiver<Command>) -> zbus::Result<()> {
    let shared = Shared::default();
    let (connection, name) = connect(config, &events, &shared)?;
    while let Ok(command) = rx.recv() {
        let (changed, seeked) = shared.lock().apply(command);
        if let Err(e) = announce(&connection, changed, seeked) {
            tracing::debug!("MPRIS signal: {e}");
        }
    }
    // Free at once for the next one: the setting can be turned off and on.
    let _ = connection.release_name(name);
    connection.close()
}

/// Puts the player on the bus, under a name of its own when another DeezRust has the usual one.
fn connect(
    config: &MediaConfig,
    events: &EventSender,
    shared: &Shared,
) -> zbus::Result<(Connection, String)> {
    let usual = format!("org.mpris.MediaPlayer2.{}", config.dbus_name);
    let attempt = |name: &str| {
        crate::dbus::builder()?
            .serve_at(
                PATH,
                Root {
                    identity: config.display_name.clone(),
                    events: Mutex::new(events.clone()),
                },
            )?
            .serve_at(
                PATH,
                Player {
                    events: Mutex::new(events.clone()),
                    shared: shared.clone(),
                },
            )?
            .name(name.to_owned())?
            .build()
    };
    match attempt(&usual) {
        Err(zbus::Error::NameTaken) => {
            let own = format!("{usual}.instance{}", std::process::id());
            attempt(&own).map(|connection| (connection, own))
        }
        other => other.map(|connection| (connection, usual)),
    }
}

/// Tells who listens what changed, in one signal, and where playback jumped to.
fn announce(
    connection: &Connection,
    changed: HashMap<&'static str, Value<'static>>,
    seeked: Option<i64>,
) -> zbus::Result<()> {
    if !changed.is_empty() {
        connection.emit_signal(
            None::<&str>,
            PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(PLAYER, changed, Vec::<&str>::new()),
        )?;
    }
    if let Some(position) = seeked {
        connection.emit_signal(None::<&str>, PATH, PLAYER, "Seeked", &position)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// What plays
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<State>>);

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Default)]
struct State {
    track: Option<Track>,
    playing: bool,
    position_us: i64,
    /// When `position_us` was true.
    at: Option<Instant>,
}

impl State {
    /// Takes `command` in. Returns the properties it changed and the position to announce.
    fn apply(&mut self, command: Command) -> (HashMap<&'static str, Value<'static>>, Option<i64>) {
        let (had_track, was) = (self.track.is_some(), self.status());
        let mut new_track = false;
        let mut seeked = None;
        match command {
            Command::Now(np, at) => {
                new_track = self.track.as_ref() != Some(&np.track);
                // Clients start a new track at 0 by themselves.
                let expected = if self.track.as_ref().map(|t| t.id) == Some(np.track.id) {
                    self.position(at)
                } else {
                    0
                };
                self.track = Some(np.track);
                seeked = self.move_to(np.playing, np.position_ms, at, expected);
            }
            Command::Playback {
                playing,
                position_ms,
                at,
            } => {
                if self.track.is_some() {
                    let expected = self.position(at);
                    seeked = self.move_to(playing, position_ms, at, expected);
                }
            }
            Command::Clear => {
                new_track = had_track;
                *self = Self::default();
            }
        }
        let mut changed = HashMap::new();
        if self.status() != was {
            changed.insert("PlaybackStatus", Value::from(self.status()));
        }
        if new_track {
            changed.insert("Metadata", Value::from(self.metadata()));
            changed.insert("CanSeek", Value::from(self.length().is_some()));
        }
        if self.track.is_some() != had_track {
            for name in ["CanPlay", "CanPause", "CanGoNext", "CanGoPrevious"] {
                changed.insert(name, Value::from(self.track.is_some()));
            }
        }
        (changed, seeked)
    }

    fn move_to(
        &mut self,
        playing: bool,
        position_ms: u64,
        at: Instant,
        expected: i64,
    ) -> Option<i64> {
        let position = i64::try_from(position_ms.saturating_mul(1000)).unwrap_or(i64::MAX);
        self.playing = playing;
        self.position_us = position;
        self.at = Some(at);
        (position.abs_diff(expected) > DRIFT_US as u64).then_some(position)
    }

    fn status(&self) -> &'static str {
        match (&self.track, self.playing) {
            (None, _) => "Stopped",
            (_, true) => "Playing",
            (_, false) => "Paused",
        }
    }

    fn length(&self) -> Option<i64> {
        self.track
            .as_ref()
            .map(|t| i64::from(t.duration_secs) * 1_000_000)
            .filter(|us| *us > 0)
    }

    /// The position at `now`, in µs.
    fn position(&self, now: Instant) -> i64 {
        let ran = match self.at {
            Some(at) if self.playing => now.saturating_duration_since(at).as_micros() as i64,
            _ => 0,
        };
        let position = self.position_us.saturating_add(ran);
        self.length()
            .map_or(position, |length| position.min(length))
    }

    fn track_path(&self) -> OwnedObjectPath {
        let path = match &self.track {
            Some(track) => format!("/dev/dyskolos/DeezRust/track/{}", track.id),
            None => "/org/mpris/MediaPlayer2/TrackList/NoTrack".into(),
        };
        ObjectPath::try_from(path)
            .expect("letters, digits and slashes")
            .into()
    }

    fn metadata(&self) -> HashMap<&'static str, Value<'static>> {
        let mut map = HashMap::new();
        map.insert("mpris:trackid", Value::from(self.track_path().into_inner()));
        let Some(track) = &self.track else {
            return map;
        };
        if let Some(length) = self.length() {
            map.insert("mpris:length", Value::from(length));
        }
        if let Some(cover) = track.album.cover.url(512) {
            map.insert("mpris:artUrl", Value::from(cover));
        }
        map.insert("xesam:title", Value::from(display_title(track)));
        let artists: Vec<String> = track.artists.iter().map(|a| a.name.clone()).collect();
        if !artists.is_empty() {
            map.insert("xesam:artist", Value::from(artists));
        }
        if !track.album.title.is_empty() {
            map.insert("xesam:album", Value::from(track.album.title.clone()));
        }
        if let Some(number) = track.track_number {
            map.insert("xesam:trackNumber", Value::from(number as i32));
        }
        if let Some(number) = track.disk_number {
            map.insert("xesam:discNumber", Value::from(number as i32));
        }
        map
    }

    /// Where `Seek` by `offset` µs leads: the spec makes it "next" past the end.
    fn seek(&self, offset: i64, now: Instant) -> Option<DesktopEvent> {
        let length = self.length()?;
        if self.position(now).saturating_add(offset) > length {
            return Some(DesktopEvent::Next);
        }
        Some(DesktopEvent::SeekBy {
            forward: offset >= 0,
            amount: Duration::from_micros(offset.unsigned_abs()),
        })
    }

    /// `SetPosition`: ignored when it is about another track, or out of this one.
    fn set_position(&self, track: &ObjectPath<'_>, position: i64) -> Option<DesktopEvent> {
        let length = self.length()?;
        let ours = self.track_path().as_str() == track.as_str();
        (ours && (0..=length).contains(&position))
            .then(|| DesktopEvent::SeekTo(Duration::from_micros(position.unsigned_abs())))
    }
}

// ---------------------------------------------------------------------------------------------
// The D-Bus objects
// ---------------------------------------------------------------------------------------------

fn send(events: &Mutex<EventSender>, event: DesktopEvent) {
    let events = events.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = events.send(event);
}

struct Root {
    identity: String,
    events: Mutex<EventSender>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        send(&self.events, DesktopEvent::ShowWindow);
    }

    fn quit(&self) {
        send(&self.events, DesktopEvent::Quit);
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        &self.identity
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        DESKTOP_ID
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Player {
    events: Mutex<EventSender>,
    shared: Shared,
}

impl Player {
    fn has_track(&self) -> bool {
        self.shared.lock().track.is_some()
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) {
        send(&self.events, DesktopEvent::Play);
    }

    fn pause(&self) {
        send(&self.events, DesktopEvent::Pause);
    }

    fn play_pause(&self) {
        send(&self.events, DesktopEvent::TogglePlayPause);
    }

    fn stop(&self) {
        send(&self.events, DesktopEvent::Stop);
    }

    fn next(&self) {
        send(&self.events, DesktopEvent::Next);
    }

    fn previous(&self) {
        send(&self.events, DesktopEvent::Previous);
    }

    fn seek(&self, offset: i64) {
        let event = self.shared.lock().seek(offset, Instant::now());
        if let Some(event) = event {
            send(&self.events, event);
        }
    }

    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        let event = self.shared.lock().set_position(&track_id, position);
        if let Some(event) = event {
            send(&self.events, event);
        }
    }

    fn open_uri(&self, _uri: &str) -> fdo::Result<()> {
        Err(fdo::Error::NotSupported("DeezRust opens no URI".into()))
    }

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        self.shared.lock().status()
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<&'static str, Value<'static>> {
        self.shared.lock().metadata()
    }

    /// In µs. Clients work it out between two `Seeked`, so its changes are not signalled.
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.shared.lock().position(Instant::now())
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.has_track()
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.has_track()
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.has_track()
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.has_track()
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.shared.lock().length().is_some()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now_playing(id: u64, position_ms: u64, playing: bool) -> NowPlaying {
        NowPlaying {
            track: Track {
                id,
                title: "Get Lucky".into(),
                duration_secs: 60,
                ..Default::default()
            },
            position_ms,
            playing,
        }
    }

    #[test]
    fn only_what_changed_is_announced() {
        let mut state = State::default();
        let start = Instant::now();
        let after = |secs| start + Duration::from_secs(secs);
        let mut now = |id, ms, playing, secs| {
            let np = Box::new(now_playing(id, ms, playing));
            let (changed, seeked) = state.apply(Command::Now(np, after(secs)));
            let mut names: Vec<_> = changed.into_keys().collect();
            names.sort_unstable();
            (names, seeked)
        };
        let (names, seeked) = now(1, 0, true, 0);
        assert!(names.contains(&"Metadata") && names.contains(&"PlaybackStatus"));
        assert!(names.contains(&"CanGoNext"));
        assert_eq!(seeked, None);
        // Five seconds later, where it should be; then somewhere else.
        assert_eq!(now(1, 5_100, true, 5), (vec![], None));
        assert_eq!(now(1, 30_000, true, 6), (vec![], Some(30_000_000)));
        assert_eq!(now(1, 31_000, false, 7), (vec!["PlaybackStatus"], None));
        // A new track starts at 0, as clients expect.
        assert_eq!(now(2, 0, false, 8), (vec!["CanSeek", "Metadata"], None));
    }

    #[test]
    fn position_runs_only_while_playing_and_stops_at_the_end() {
        let mut state = State::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        state.apply(Command::Now(Box::new(now_playing(1, 50_000, true)), start));
        assert_eq!(state.position(at(4)), 54_000_000);
        assert_eq!(state.position(at(40)), 60_000_000);
        state.apply(Command::Playback {
            playing: false,
            position_ms: 50_000,
            at: start,
        });
        assert_eq!(state.position(at(40)), 50_000_000);
    }

    #[test]
    fn seeks_follow_the_spec() {
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(state.seek(1, now), None, "nothing plays");
        state.apply(Command::Now(Box::new(now_playing(7, 50_000, false)), now));
        assert_eq!(
            state.seek(-5_000_000, now),
            Some(DesktopEvent::SeekBy {
                forward: false,
                amount: Duration::from_secs(5)
            })
        );
        assert_eq!(state.seek(11_000_000, now), Some(DesktopEvent::Next));
        let track = state.track_path();
        assert_eq!(
            state.set_position(&track, 12_000_000),
            Some(DesktopEvent::SeekTo(Duration::from_secs(12)))
        );
        assert_eq!(state.set_position(&track, -1), None);
        assert_eq!(state.set_position(&track, 61_000_000), None);
        let other = ObjectPath::try_from("/other").unwrap();
        assert_eq!(state.set_position(&other, 12_000_000), None);
    }
}
