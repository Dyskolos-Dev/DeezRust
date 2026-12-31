//! Between the player and Deezer: opening the streams it asks for, turning its events into the
//! UI's, keeping mixes endless and telling Deezer what was listened to.
use super::resume::{Carried, Resume};
use super::{is_network, Shared};
use crate::backend::{
    is_episode, track_episode, BackendError, BackendEvent, ErrorKind, PlayerEvent as UiEvent,
    RepeatMode,
};
use dz_core::{Id, Mix, Track};
use dz_deezer::{Session, TrackStream};
use dz_player::{
    MediaSource, PlaybackState, Player, PlayerEvent, PlayerStatus, SourceError, SourceProvider,
};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;

/// A track that cannot be opened because the network is down is tried again for a minute
/// (the player shows it as buffering) before it is skipped.
const NETWORK_RETRIES: u32 = 20;
const RETRY_AFTER: Duration = Duration::from_secs(3);
/// A mix gets more tracks when this few are left after the current one.
const MIX_MARGIN: usize = 2;
/// Deezer counts a listen after 30 s.
const LISTEN_MS: u64 = 30_000;

/// Opens tracks for the player: the downloaded copy if there is one, or Deezer's stream at the
/// quality of the settings.
pub struct Source {
    pub shared: Arc<Shared>,
    pub runtime: Handle,
}

impl SourceProvider for Source {
    fn open(&self, track: &Track) -> Result<MediaSource, SourceError> {
        // Called on a decode thread of the player, which may block.
        let copy = (!is_episode(track)).then(|| self.shared.offline.source(track.id));
        if let Some((source, quality)) = copy.flatten() {
            self.shared.forget_failure(track.id);
            self.shared.note_quality(track.id, quality);
            return Ok(source);
        }
        // As a task: the app may close while it waits for the network, which just ends it then.
        let (shared, wanted) = (self.shared.clone(), track.clone());
        let opening = self
            .runtime
            .spawn(async move { open(&shared, &wanted).await });
        let opened = self.runtime.block_on(opening);
        match opened.unwrap_or_else(|e| Err(BackendError::new(e.to_string()))) {
            Ok(stream) => {
                self.shared.forget_failure(track.id);
                if let Some(quality) = stream.quality() {
                    self.shared.note_quality(track.id, quality);
                }
                let (hint, len) = (stream.format().extension(), stream.len());
                let mut source = MediaSource::new(stream);
                if let Some(hint) = hint {
                    source = source.with_hint(hint);
                }
                if let Some(len) = len {
                    source = source.with_byte_len(len);
                }
                Ok(source)
            }
            Err(e) => {
                self.shared.note_failure(track.id, e.text.clone());
                Err(Box::new(e))
            }
        }
    }
}

impl Shared {
    /// The session; without network since the start, the one that opens once there is some, for
    /// as long as other failures of the network are waited for.
    async fn current_or_wait(&self, retries: &mut u32) -> Result<Session, BackendError> {
        loop {
            match self.current() {
                Err(e) if e.kind == ErrorKind::Network && *retries < NETWORK_RETRIES => {
                    *retries += 1;
                    tokio::time::sleep(RETRY_AFTER).await;
                }
                current => return current,
            }
        }
    }
}

async fn open(shared: &Arc<Shared>, track: &Track) -> Result<TrackStream, BackendError> {
    let mut retries = 0;
    loop {
        let session = shared.current_or_wait(&mut retries).await?;
        let opened = match track_episode(track) {
            Some(episode) => session.open_episode(&episode).await,
            None => session.open_track(track, shared.quality()).await,
        };
        match opened {
            Ok(stream) => return Ok(stream),
            // Episodes live on their publisher's servers: one being down says nothing of ours.
            Err(e) if is_network(&e) && is_episode(track) => return Err(shared.phrase(&e)),
            Err(e) if is_network(&e) && retries < NETWORK_RETRIES => {
                retries += 1;
                shared.went_offline();
                tokio::time::sleep(RETRY_AFTER).await;
            }
            Err(e) => return Err(shared.fail(&session, e).await),
        }
    }
}

fn repeat_mode(mode: dz_player::RepeatMode) -> RepeatMode {
    match mode {
        dz_player::RepeatMode::Off => RepeatMode::Off,
        dz_player::RepeatMode::All => RepeatMode::All,
        dz_player::RepeatMode::One => RepeatMode::One,
    }
}

fn is_playing(state: PlaybackState) -> bool {
    matches!(state, PlaybackState::Playing | PlaybackState::Buffering)
}

fn track_ms(track: Option<&Track>) -> u64 {
    track.map_or(0, |t| u64::from(t.duration_secs) * 1000)
}

fn queue_events(queue: dz_player::QueueSnapshot) -> [UiEvent; 3] {
    [
        UiEvent::Queue {
            tracks: queue.tracks,
            index: queue.current,
        },
        UiEvent::Shuffle(queue.shuffle),
        UiEvent::Repeat(repeat_mode(queue.repeat)),
    ]
}

/// The player's whole state as events, for a UI that just subscribed.
pub fn snapshot(status: PlayerStatus) -> Vec<BackendEvent> {
    let duration_ms = status
        .duration_ms
        .unwrap_or_else(|| track_ms(status.track.as_ref()));
    let mut events = queue_events(status.queue).to_vec();
    events.extend([
        UiEvent::TrackChanged(status.track.map(Box::new)),
        UiEvent::Playing(is_playing(status.state)),
        UiEvent::Position {
            position_ms: status.position_ms,
            duration_ms,
        },
        UiEvent::Volume(status.volume),
    ]);
    events.into_iter().map(BackendEvent::Player).collect()
}

/// Forwards the player's events on a thread of its own, as long as the player lives.
pub fn follow(
    shared: Arc<Shared>,
    player: Player,
    resume: Arc<Resume>,
    runtime: Handle,
) -> std::io::Result<()> {
    let events = player.subscribe();
    std::thread::Builder::new()
        .name("deezrust-player-events".into())
        .spawn(move || {
            let mut listen = Listen::default();
            let mut track_duration = 0;
            let (mut playing, mut low) = (false, false);
            let extend = || runtime.spawn(extend_mix(shared.clone(), player.clone()));
            while let Ok(event) = events.recv() {
                match event {
                    PlayerEvent::TrackChanged { track, .. } => {
                        track_duration = track_ms(track.as_ref());
                        listen = match resume.carried().filter(|_| track.is_some()) {
                            Some(carried) => Listen::going_on(track.clone(), carried),
                            None => Listen::new(track.clone()),
                        };
                        resume.heard(listen.heard_ms);
                        resume.changed();
                        shared.player_event(UiEvent::TrackChanged(track.map(Box::new)));
                    }
                    PlayerEvent::StateChanged(state) => {
                        playing = is_playing(state);
                        if !playing {
                            resume.changed();
                        } else if resume.release() && low {
                            // The mix did not grow while its queue waited.
                            extend();
                        }
                        shared.player_event(UiEvent::Playing(playing));
                    }
                    PlayerEvent::Position {
                        position_ms,
                        duration_ms,
                    } => {
                        let duration_ms = duration_ms.unwrap_or(track_duration);
                        if let Some(track) = listen.heard(position_ms, duration_ms) {
                            runtime.spawn(log_listen(shared.clone(), track));
                        }
                        resume.heard(listen.heard_ms);
                        if playing {
                            resume.moved();
                        } else {
                            resume.changed();
                        }
                        shared.player_event(UiEvent::Position {
                            position_ms,
                            duration_ms,
                        });
                    }
                    PlayerEvent::QueueChanged(queue) => {
                        low = runs_low(&queue);
                        if low && !resume.is_waiting() {
                            extend();
                        }
                        resume.changed();
                        for event in queue_events(queue) {
                            shared.player_event(event);
                        }
                    }
                    PlayerEvent::EndOfQueue => {
                        extend();
                    }
                    PlayerEvent::Error { track, message } => {
                        shared.player_event(UiEvent::Error(shared.playback_error(track, &message)));
                    }
                    // The UI sets the volume itself: an echo would fight the slider.
                    PlayerEvent::VolumeChanged { .. } | PlayerEvent::DeviceChanged { .. } => {}
                }
            }
        })
        .map(drop)
}

/// The last tracks of the queue are playing.
fn runs_low(queue: &dz_player::QueueSnapshot) -> bool {
    queue.repeat == dz_player::RepeatMode::Off
        && queue
            .current
            .is_some_and(|i| queue.tracks.len().saturating_sub(i + 1) <= MIX_MARGIN)
}

async fn log_listen(shared: Arc<Shared>, track: Track) {
    let Ok(session) = shared.current() else {
        return;
    };
    let quality = shared.quality_of(track.id);
    if let Err(e) = session.log_listen(&track, quality).await {
        tracing::debug!("listen not logged: {e}");
    }
}

/// How long the current track has really been heard: pauses and seeks do not count.
#[derive(Default)]
struct Listen {
    track: Option<Track>,
    heard_ms: u64,
    last_ms: u64,
}

impl Listen {
    fn new(track: Option<Track>) -> Self {
        Self {
            // Episodes are not songs: Deezer does not count them this way.
            track: track.filter(|t| !is_episode(t)),
            ..Self::default()
        }
    }

    /// The listen of a track that came back with the app: what was heard before counts, once.
    fn going_on(track: Option<Track>, carried: Carried) -> Self {
        let mut listen = Self::new(track);
        listen.heard_ms = carried.heard_ms;
        listen.last_ms = carried.position_ms;
        if carried.heard_ms >= Self::enough(track_ms(listen.track.as_ref())) {
            listen.track = None;
        }
        listen
    }

    /// How much of a track must be heard for it to count.
    fn enough(duration_ms: u64) -> u64 {
        match duration_ms {
            0 => LISTEN_MS,
            ms => LISTEN_MS.min(ms / 2),
        }
    }

    /// Returns the track once, when it has been heard long enough to count.
    fn heard(&mut self, position_ms: u64, duration_ms: u64) -> Option<Track> {
        let step = position_ms.saturating_sub(self.last_ms);
        self.last_ms = position_ms;
        // Positions come about 4 times a second: a larger step is a seek.
        if step <= 1_500 {
            self.heard_ms += step;
        }
        if self.heard_ms < Self::enough(duration_ms) {
            return None;
        }
        self.track.take()
    }
}

/// Adds the next tracks of the mix being played, if one is.
async fn extend_mix(shared: Arc<Shared>, player: Player) {
    if shared.extending.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Err(e) = try_extend(&shared, &player).await {
        shared.emit(BackendEvent::Error(e.text));
    }
    shared.extending.store(false, Ordering::Release);
}

async fn try_extend(shared: &Arc<Shared>, player: &Player) -> Result<(), BackendError> {
    let mut retries = 0;
    while let Some(playing) = shared.mix() {
        let session = match shared.current_or_wait(&mut retries).await {
            Ok(session) => session,
            // The next track asks again.
            Err(e) if e.kind == ErrorKind::Network => return Ok(()),
            Err(e) => return Err(e),
        };
        let queue = player.status().queue.tracks;
        let mix = Mix {
            id: playing.id.clone(),
            ..Mix::default()
        };
        let mut batch = session.mix_tracks(&mix).await;
        // What the user just cleared does not come back at once.
        let mut known = queue.clone();
        known.extend(shared.cleared(&playing));
        if let (Ok(tracks), Some(last)) = (&batch, queue.iter().rfind(|t| !is_episode(t))) {
            if fresh(tracks, &known).is_empty() {
                // This mix has nothing new left: go on from where it led.
                batch = session.track_mix(last.id).await;
            }
        }
        match batch {
            Ok(tracks) => {
                let mut more = fresh(&tracks, &known);
                if more.is_empty() {
                    let recent = &queue[queue.len().saturating_sub(10)..];
                    more = fresh(&tracks, recent);
                }
                // Something else may have been started meanwhile.
                if shared.mix().as_ref() == Some(&playing) && !more.is_empty() {
                    player.append(more);
                }
                return Ok(());
            }
            Err(e) if is_network(&e) && retries < NETWORK_RETRIES => {
                retries += 1;
                shared.went_offline();
                tokio::time::sleep(RETRY_AFTER).await;
            }
            Err(e) => return Err(shared.fail(&session, e).await),
        }
    }
    Ok(())
}

/// The playable tracks of `batch` that are not in `queue`, once each.
fn fresh(batch: &[Track], queue: &[Track]) -> Vec<Track> {
    let mut seen: HashSet<Id> = queue.iter().map(|t| t.id).collect();
    batch
        .iter()
        .filter(|t| t.readable && seen.insert(t.id))
        .cloned()
        .collect()
}

/// Leaves out the tracks Deezer no longer streams, but for the one asked for (its failure
/// tells the user why). Returns where that one is now.
pub fn playable(tracks: Vec<Track>, start: usize) -> (Vec<Track>, usize) {
    let mut kept = Vec::with_capacity(tracks.len());
    let mut new_start = 0;
    for (i, track) in tracks.into_iter().enumerate() {
        if i == start {
            new_start = kept.len();
        }
        if track.readable || i == start {
            kept.push(track);
        }
    }
    (kept, new_start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: Id, readable: bool) -> Track {
        Track {
            id,
            readable,
            duration_secs: 200,
            ..Track::default()
        }
    }

    fn ids(tracks: &[Track]) -> Vec<Id> {
        tracks.iter().map(|t| t.id).collect()
    }

    #[test]
    fn unreadable_tracks_are_left_out_but_the_chosen_one() {
        let list = || {
            vec![
                track(1, false),
                track(2, true),
                track(3, false),
                track(4, true),
            ]
        };
        let (tracks, start) = playable(list(), 3);
        assert_eq!((ids(&tracks), start), (vec![2, 4], 1));
        let (tracks, start) = playable(list(), 2);
        assert_eq!((ids(&tracks), start), (vec![2, 3, 4], 1));
        assert_eq!(playable(Vec::new(), 0), (Vec::new(), 0));
    }

    #[test]
    fn mixes_never_repeat_what_is_queued() {
        let batch = [
            track(1, true),
            track(2, true),
            track(2, true),
            track(3, false),
        ];
        assert_eq!(ids(&fresh(&batch, &[track(1, true)])), [2]);
        assert!(fresh(&batch, &[track(1, true), track(2, true)]).is_empty());
    }

    #[test]
    fn the_queue_runs_low_near_its_end_only() {
        let queue = |current, repeat| dz_player::QueueSnapshot {
            tracks: (1..=10).map(|id| track(id, true)).collect(),
            current,
            repeat,
            ..Default::default()
        };
        use dz_player::RepeatMode::{All, Off};
        assert!(!runs_low(&queue(Some(6), Off)));
        assert!(runs_low(&queue(Some(7), Off)));
        assert!(runs_low(&queue(Some(9), Off)));
        assert!(!runs_low(&queue(Some(9), All)));
        assert!(!runs_low(&queue(None, Off)));
    }

    #[test]
    fn a_listen_counts_once_after_thirty_seconds_really_heard() {
        let mut listen = Listen::new(Some(track(7, true)));
        // A seek forward is not listening.
        assert_eq!(listen.heard(250, 200_000), None);
        assert_eq!(listen.heard(120_000, 200_000), None);
        let mut logged = Vec::new();
        for i in 1..=200 {
            logged.extend(listen.heard(120_000 + i * 250, 200_000));
        }
        assert_eq!(ids(&logged), [7]);
    }

    #[test]
    fn a_listen_goes_on_after_a_restart_and_counts_once() {
        let back = |heard_ms| {
            let position_ms = 100_000;
            let carried = Carried {
                heard_ms,
                position_ms,
            };
            let mut listen = Listen::going_on(Some(track(7, true)), carried);
            // Announced where it was: nothing of that was heard.
            assert_eq!(listen.heard(100_000, 200_000), None);
            (1..=200).find_map(|i| {
                let logged = listen.heard(100_000 + i * 250, 200_000);
                logged.map(|_| i * 250)
            })
        };
        assert_eq!(back(0), Some(30_000));
        assert_eq!(back(20_000), Some(10_000));
        // Deezer was told before the restart.
        assert_eq!(back(30_000), None);
    }

    #[test]
    fn short_tracks_count_at_half_and_episodes_never() {
        let mut listen = Listen::new(Some(track(7, true)));
        let heard = (1..=40).find_map(|i| listen.heard(i * 250, 10_000).map(|_| i * 250));
        assert_eq!(heard, Some(5_000));
        let episode = crate::backend::episode_track(&dz_core::Episode::default(), "Show");
        let mut listen = Listen::new(Some(episode));
        assert!((1..=400).all(|i| listen.heard(i * 250, 100_000).is_none()));
    }
}
