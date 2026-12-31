//! Follows the track playing to tell plays from skips: a track counts once it has been heard for
//! 30 seconds or for half of its length, whichever comes first.
use super::store::{Play, Skip};
use dz_core::Track;

/// Heard this long, a track counts whatever its length.
pub const PLAY_MS: u64 = 30_000;
/// Two positions further apart than this are a seek (or a stall), not listening.
const MAX_STEP_MS: u64 = 2_500;
/// While a counted track plays on, how often what was heard of it is written down (a crash then
/// loses at most this much).
const SAVE_EVERY_MS: u64 = 10_000;

/// Whether `listened_ms` of a track `duration_ms` long counts as a play (a duration of 0 is
/// unknown: only the 30 s count then).
pub fn counts(listened_ms: u64, duration_ms: u64) -> bool {
    listened_ms >= PLAY_MS || (duration_ms > 0 && listened_ms * 2 >= duration_ms)
}

/// What the stats file should be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// A track just counted.
    Play(Play),
    /// More of the counted track (that of `ts`) was heard.
    Heard {
        track_id: dz_core::Id,
        ts: i64,
        seconds: u32,
    },
    Skip(Skip),
}

#[derive(Debug)]
struct Current {
    play: Play,
    duration_ms: u64,
    listened_ms: u64,
    /// What of it was heard before the app was closed.
    before_ms: u64,
    /// The last position the player gave.
    position: Option<u64>,
    playing: bool,
    /// The play was written down.
    counted: bool,
    /// What was last written down of it.
    saved_ms: u64,
}

impl Current {
    fn new(play: Play, duration_ms: u64) -> Self {
        Self {
            play,
            duration_ms,
            listened_ms: 0,
            before_ms: 0,
            position: None,
            playing: true,
            counted: false,
            saved_ms: 0,
        }
    }

    fn heard(&self) -> Note {
        Note::Heard {
            track_id: self.play.track_id,
            ts: self.play.ts,
            seconds: (self.listened_ms / 1000) as u32,
        }
    }
}

/// The track being listened to, and how much of it was heard.
#[derive(Debug, Default)]
pub struct Listening {
    current: Option<Current>,
}

impl Listening {
    /// A new track starts (at Unix time `now`): the last one is done.
    pub fn start(&mut self, track: &Track, source: &str, offline: bool, now: i64) -> Vec<Note> {
        let notes = self.finish();
        self.current = Some(Current::new(
            Play::of(track, now, source, offline),
            u64::from(track.duration_secs) * 1000,
        ));
        notes
    }

    /// The track that just started was playing when the app was closed, `heard_ms` of it heard:
    /// it is still the same listen, which counts once.
    pub fn goes_on(&mut self, heard_ms: u64) {
        if let Some(current) = &mut self.current {
            current.listened_ms = heard_ms;
            current.before_ms = heard_ms;
            current.saved_ms = heard_ms;
            current.counted = counts(heard_ms, current.duration_ms);
        }
    }

    /// The music starts (at Unix time `now`), maybe long after the track was announced.
    pub fn begins(&mut self, offline: bool, now: i64) {
        if let Some(current) = &mut self.current {
            if current.listened_ms == current.before_ms {
                current.play.ts = now;
                current.play.offline = offline;
            }
        }
    }

    /// The track that plays, if any.
    pub fn track_id(&self) -> Option<dz_core::Id> {
        self.current.as_ref().map(|c| c.play.track_id)
    }

    /// Playing or paused.
    pub fn playing(&mut self, playing: bool) {
        if let Some(current) = &mut self.current {
            current.playing = playing;
            // Whatever moved meanwhile was not heard.
            current.position = None;
        }
    }

    /// Where the player is in the track (at Unix time `now`). Small steps forward while playing
    /// are listening; jumps are seeks. Coming back to the start from the end is the same track
    /// again (repeat one).
    pub fn position(&mut self, position_ms: u64, duration_ms: u64, now: i64) -> Vec<Note> {
        let Some(current) = &mut self.current else {
            return Vec::new();
        };
        if duration_ms > 0 {
            current.duration_ms = duration_ms;
        }
        let last = current.position.replace(position_ms);
        let looped = last.is_some_and(|last| {
            let end = current.duration_ms.saturating_sub(MAX_STEP_MS * 2);
            current.duration_ms > 0 && last >= end && position_ms < MAX_STEP_MS
        });
        if looped && current.listened_ms > 0 {
            let play = Play {
                ts: now,
                seconds: 0,
                ..current.play.clone()
            };
            let duration = current.duration_ms;
            let mut notes = self.finish();
            let mut again = Current::new(play, duration);
            again.position = Some(position_ms);
            self.current = Some(again);
            notes.extend(self.check());
            return notes;
        }
        if let Some(last) = last.filter(|_| current.playing) {
            let step = position_ms.saturating_sub(last);
            if position_ms > last && step <= MAX_STEP_MS {
                current.listened_ms += step;
            }
        }
        self.check()
    }

    /// Counts the track once it has been heard enough, then notes how much more is heard.
    fn check(&mut self) -> Vec<Note> {
        let Some(current) = &mut self.current else {
            return Vec::new();
        };
        if !current.counted {
            if !counts(current.listened_ms, current.duration_ms) {
                return Vec::new();
            }
            current.counted = true;
            current.saved_ms = current.listened_ms;
            let mut play = current.play.clone();
            play.seconds = (current.listened_ms / 1000) as u32;
            return vec![Note::Play(play)];
        }
        if current.listened_ms >= current.saved_ms + SAVE_EVERY_MS {
            current.saved_ms = current.listened_ms;
            return vec![current.heard()];
        }
        Vec::new()
    }

    /// The track is over (another starts, the queue ended, recording was turned off…).
    pub fn finish(&mut self) -> Vec<Note> {
        let Some(current) = self.current.take() else {
            return Vec::new();
        };
        if current.counted {
            if current.listened_ms > current.saved_ms {
                return vec![current.heard()];
            }
            return Vec::new();
        }
        if current.listened_ms == current.before_ms {
            return Vec::new();
        }
        vec![Note::Skip(Skip {
            ts: current.play.ts,
            track_id: current.play.track_id,
            seconds: (current.listened_ms / 1000) as u32,
        })]
    }

    /// Stops following the track without noting anything (recording turned off).
    pub fn forget(&mut self) {
        self.current = None;
    }
}
