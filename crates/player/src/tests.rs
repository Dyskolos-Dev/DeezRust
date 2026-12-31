//! End-to-end tests of the engine through the null output: real decoding of generated WAV
//! files, the real mixer and DSP, the audio captured instead of played.
use crate::testutil::{sine, wav_bytes};
use crate::{
    MediaSource, NullCapture, NullOutput, OutputKind, PlaybackState, Player, PlayerEvent,
    QueueSnapshot, RepeatMode, SourceError,
};
use crossbeam_channel::Receiver;
use dz_core::model::Track;
use dz_core::settings::Audio;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const BROKEN: u64 = 99;

/// Generated tracks by id: (sample rate, mono samples).
struct Library(HashMap<u64, (u32, Vec<f32>)>);

/// The ids of the tracks opened so far, in order.
type Opened = Arc<Mutex<Vec<u64>>>;

impl Library {
    fn new() -> Self {
        Self(HashMap::new())
    }

    fn sine(mut self, id: u64, freq: f32, rate: u32, secs: f32) -> Self {
        let frames = (rate as f32 * secs) as usize;
        self.0.insert(id, (rate, sine(freq, rate, frames, 0.3)));
        self
    }

    fn dc(mut self, id: u64, level: f32, secs: f32) -> Self {
        let frames = (RATE as f32 * secs) as usize;
        self.0.insert(id, (RATE, vec![level; frames]));
        self
    }

    fn provider(self, opened: Opened) -> Arc<dyn crate::SourceProvider> {
        let files: HashMap<u64, (u32, Vec<u8>)> = self
            .0
            .into_iter()
            .map(|(id, (rate, pcm))| (id, (rate, wav_bytes(&pcm, rate, 1))))
            .collect();
        Arc::new(move |track: &Track| -> Result<MediaSource, SourceError> {
            opened.lock().push(track.id);
            if track.id == BROKEN {
                return Ok(MediaSource::new(Cursor::new(vec![0u8; 1000])));
            }
            let (_, bytes) = files.get(&track.id).ok_or("no such track")?;
            Ok(MediaSource::new(Cursor::new(bytes.clone())).with_hint("wav"))
        })
    }
}

fn track(id: u64) -> Track {
    Track {
        id,
        title: format!("track {id}"),
        readable: true,
        ..Default::default()
    }
}

fn settings() -> Audio {
    Audio {
        volume: 1.0,
        normalize: false,
        ..Audio::default()
    }
}

fn player(lib: Library, audio: Audio, speed: f32) -> (Player, Receiver<PlayerEvent>, NullCapture) {
    let (player, events, capture, _) = recorded_player(lib, audio, speed);
    (player, events, capture)
}

fn recorded_player(
    lib: Library,
    audio: Audio,
    speed: f32,
) -> (Player, Receiver<PlayerEvent>, NullCapture, Opened) {
    let capture = NullCapture::new();
    let output = OutputKind::Null(NullOutput {
        sample_rate: RATE,
        speed,
        capture: Some(capture.clone()),
    });
    let opened = Opened::default();
    let provider = lib.provider(opened.clone());
    let player = Player::with_output(provider, audio, output).unwrap();
    let events = player.subscribe();
    (player, events, capture, opened)
}

/// Tracks 1 to `n`, each of a constant level of its own: the audio tells which one it is.
fn levels(n: u64, secs: f32) -> (Library, Vec<Track>) {
    let lib = (1..=n).fold(Library::new(), |lib, id| lib.dc(id, id as f32 / 10.0, secs));
    (lib, (1..=n).map(track).collect())
}

/// Which tracks of [`levels`] were heard, in order (silence, as around a pause, left out).
fn heard(capture: &NullCapture) -> Vec<u64> {
    let mut ids: Vec<u64> = capture
        .samples()
        .iter()
        .map(|s| (s * 10.0).round() as u64)
        .filter(|id| *id > 0)
        .collect();
    ids.dedup();
    ids
}

fn wait_opened(opened: &Opened, id: u64) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !opened.lock().contains(&id) {
        assert!(Instant::now() < deadline, "track {id} was never opened");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The tracks that started, until playback stops.
fn started_until_the_stop(rx: &Receiver<PlayerEvent>) -> Vec<u64> {
    let mut started = Vec::new();
    wait_for(rx, 30, "the stop", |e| {
        match e {
            PlayerEvent::TrackChanged { track: Some(t), .. } => started.push(t.id),
            PlayerEvent::Error { message, .. } => panic!("unexpected error: {message}"),
            _ => {}
        }
        matches!(e, PlayerEvent::StateChanged(PlaybackState::Stopped))
    });
    started
}

/// Waits for an event matching `pred`, returning it; panics after `secs`.
fn wait_for(
    rx: &Receiver<PlayerEvent>,
    secs: u64,
    what: &str,
    mut pred: impl FnMut(&PlayerEvent) -> bool,
) -> PlayerEvent {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(ev) if pred(&ev) => return ev,
            Ok(_) => {}
            Err(_) => panic!("timed out waiting for {what}"),
        }
    }
}

fn track_changed_to(id: u64) -> impl FnMut(&PlayerEvent) -> bool {
    move |e| matches!(e, PlayerEvent::TrackChanged { track: Some(t), .. } if t.id == id)
}

fn is_state(state: PlaybackState) -> impl FnMut(&PlayerEvent) -> bool {
    move |e| matches!(e, PlayerEvent::StateChanged(s) if *s == state)
}

fn position_at_least(ms: u64) -> impl FnMut(&PlayerEvent) -> bool {
    move |e| matches!(e, PlayerEvent::Position { position_ms, .. } if *position_ms >= ms)
}

#[test]
fn plays_the_queue_in_order_gaplessly_then_stops() {
    let lib = Library::new()
        .sine(1, 440.0, RATE, 0.3)
        .sine(2, 660.0, 44_100, 0.3)
        .sine(3, 880.0, RATE, 0.3);
    let (player, rx, capture) = player(lib, settings(), 6.0);
    player.set_queue(vec![track(1), track(2), track(3)], 0);

    let mut order = Vec::new();
    let mut saw_end = false;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let ev = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("playback should finish");
        match ev {
            PlayerEvent::TrackChanged {
                track: Some(t),
                index,
            } => {
                assert_eq!(index, Some(order.len()));
                order.push(t.id);
            }
            PlayerEvent::EndOfQueue => saw_end = true,
            PlayerEvent::StateChanged(PlaybackState::Stopped) if !order.is_empty() => break,
            PlayerEvent::Error { message, .. } => panic!("unexpected error: {message}"),
            _ => {}
        }
    }
    assert_eq!(order, vec![1, 2, 3]);
    assert!(saw_end, "EndOfQueue is sent");
    // Gapless: exactly the three tracks' frames (the 44.1 kHz one resampled to 0.3 s at 48 kHz).
    assert_eq!(capture.frames(), 3 * 14_400);
    let status = player.status();
    assert_eq!(status.state, PlaybackState::Stopped);
    assert_eq!(status.queue.tracks.len(), 3);
}

#[test]
fn a_broken_track_is_reported_and_skipped() {
    let lib = Library::new()
        .sine(1, 440.0, RATE, 0.2)
        .sine(3, 440.0, RATE, 0.2);
    let (player, rx, _capture) = player(lib, settings(), 6.0);
    player.set_queue(vec![track(1), track(BROKEN), track(3)], 0);
    let err = wait_for(&rx, 10, "the error", |e| {
        matches!(e, PlayerEvent::Error { .. })
    });
    match err {
        PlayerEvent::Error { track, message } => {
            assert_eq!(track.map(|t| t.id), Some(BROKEN));
            assert!(message.contains("decode"), "{message}");
        }
        _ => unreachable!(),
    }
    wait_for(&rx, 10, "track 3", track_changed_to(3));
    wait_for(&rx, 10, "the stop", is_state(PlaybackState::Stopped));
}

#[test]
fn a_queue_of_broken_tracks_stops_instead_of_looping() {
    let (player, rx, _capture) = player(Library::new(), settings(), 6.0);
    player.set_repeat(RepeatMode::All);
    player.set_queue(vec![track(BROKEN), track(BROKEN)], 0);
    wait_for(&rx, 10, "the stop", is_state(PlaybackState::Stopped));
    let errors = rx
        .try_iter()
        .filter(|e| matches!(e, PlayerEvent::Error { .. }))
        .count();
    assert!(errors <= 1, "no endless error loop ({errors} more)");
}

#[test]
fn seek_and_previous() {
    let lib = Library::new()
        .sine(1, 440.0, RATE, 2.0)
        .sine(2, 550.0, RATE, 8.0);
    let (player, rx, _capture) = player(lib, settings(), 4.0);
    player.set_queue(vec![track(1), track(2)], 1);
    wait_for(&rx, 10, "track 2", track_changed_to(2));
    player.seek(5_000);
    // Events queued before the seek are older positions near 0.
    let pos = wait_for(&rx, 10, "the seek", position_at_least(4_000));
    assert!(
        matches!(pos, PlayerEvent::Position { position_ms, .. } if (5_000..5_200).contains(&position_ms)),
        "{pos:?}"
    );
    // The duration comes from the decoder (the track has no `duration_secs`).
    let pos = wait_for(&rx, 10, "progress", position_at_least(5_500));
    assert!(
        matches!(
            pos,
            PlayerEvent::Position {
                duration_ms: Some(8_000),
                ..
            }
        ),
        "{pos:?}"
    );

    // Past 3 s, previous restarts the track (no track change).
    player.previous();
    wait_for(&rx, 10, "the restart", |e| {
        assert!(
            !matches!(e, PlayerEvent::TrackChanged { .. }),
            "restart, not a track change: {e:?}"
        );
        matches!(e, PlayerEvent::Position { position_ms, .. } if *position_ms < 500)
    });
    // Before 3 s, it goes to the previous track.
    player.previous();
    wait_for(&rx, 10, "track 1", track_changed_to(1));
}

#[test]
fn crossfade_overlaps_the_tracks_at_constant_power() {
    let lib = Library::new().dc(1, 0.4, 1.0).dc(2, 0.4, 1.0);
    let audio = Audio {
        crossfade_secs: 0.4,
        ..settings()
    };
    let (player, rx, capture) = player(lib, audio, 6.0);
    player.set_queue(vec![track(1), track(2)], 0);
    wait_for(&rx, 20, "the stop", is_state(PlaybackState::Stopped));
    let frames = capture.frames() as i64;
    let expected = (2.0 - 0.4) * RATE as f64;
    assert!(
        (frames - expected as i64).abs() < 64,
        "{frames} frames, expected ≈ {expected}"
    );
    // Equal-power on correlated signals: the mix peaks at √2 × 0.4 mid-fade.
    let peak = capture.samples().iter().fold(0f32, |m, s| m.max(*s));
    assert!((peak - 0.4 * 2f32.sqrt()).abs() < 0.01, "peak {peak}");
}

#[test]
fn pause_holds_the_position_and_resume_continues() {
    let lib = Library::new().sine(1, 440.0, RATE, 6.0);
    let (player, rx, capture) = player(lib, settings(), 3.0);
    player.set_queue(vec![track(1)], 0);
    wait_for(&rx, 10, "progress", position_at_least(1_000));
    player.pause();
    wait_for(&rx, 5, "paused", is_state(PlaybackState::Paused));
    std::thread::sleep(Duration::from_millis(150));
    let held = capture.frames();
    let pos = player.status().position_ms;
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(capture.frames(), held, "nothing plays while paused");
    assert_eq!(player.status().position_ms, pos);
    player.toggle();
    wait_for(&rx, 5, "playing", is_state(PlaybackState::Playing));
    wait_for(&rx, 10, "progress", position_at_least(pos + 500));
}

#[test]
fn normalisation_follows_gain_db_live() {
    let lib = Library::new().dc(1, 0.4, 10.0);
    let audio = Audio {
        normalize: true,
        ..settings()
    };
    let (player, rx, capture) = player(lib, audio.clone(), 2.0);
    let mut t = track(1);
    t.gain_db = Some(-8.0); // -14 - (-8) = -6 dB
    player.set_queue(vec![t], 0);
    wait_for(&rx, 10, "progress", position_at_least(500));
    let last = *capture.samples().last().unwrap();
    assert!((last - 0.4 * 0.501).abs() < 0.005, "{last}");

    player.set_audio_settings(Audio {
        normalize: false,
        ..audio
    });
    std::thread::sleep(Duration::from_millis(600));
    let last = *capture.samples().last().unwrap();
    assert!((last - 0.4).abs() < 0.005, "{last}");
}

#[test]
fn appending_at_the_end_of_the_queue_continues() {
    let lib = Library::new()
        .sine(1, 440.0, RATE, 0.4)
        .sine(2, 660.0, RATE, 0.4);
    let (player, rx, _capture) = player(lib, settings(), 4.0);
    player.set_queue(vec![track(1)], 0);
    wait_for(&rx, 10, "EndOfQueue", |e| {
        matches!(e, PlayerEvent::EndOfQueue)
    });
    player.append(vec![track(2)]);
    wait_for(&rx, 10, "track 2", track_changed_to(2));
    wait_for(&rx, 10, "the stop", is_state(PlaybackState::Stopped));
}

#[test]
fn switching_device_keeps_the_position() {
    let lib = Library::new().sine(1, 440.0, RATE, 8.0);
    let (player, rx, _capture) = player(lib, settings(), 3.0);
    player.set_queue(vec![track(1)], 0);
    wait_for(&rx, 10, "progress", position_at_least(2_000));
    let before = player.status().position_ms;
    player.set_output_device(Some(crate::NULL_DEVICE_NAME.into()));
    wait_for(&rx, 5, "the device change", |e| {
        matches!(e, PlayerEvent::DeviceChanged { .. })
    });
    let pos = wait_for(&rx, 5, "a position", |e| {
        matches!(e, PlayerEvent::Position { .. })
    });
    match pos {
        PlayerEvent::Position { position_ms, .. } => {
            assert!(position_ms + 150 >= before, "{position_ms} < {before}")
        }
        _ => unreachable!(),
    }
    assert!(
        rx.try_iter()
            .all(|e| !matches!(e, PlayerEvent::TrackChanged { .. })),
        "same track"
    );
}

#[test]
fn a_restored_queue_waits_unopened_then_goes_on_from_there() {
    let (lib, tracks) = levels(3, 2.0);
    let (player, rx, capture, opened) = recorded_player(lib, settings(), 4.0);
    let saved = QueueSnapshot {
        tracks,
        current: Some(1),
        repeat: RepeatMode::All,
        ..Default::default()
    };
    player.restore(saved.clone(), 1_500);
    assert!(player.settle(Duration::from_secs(20)));
    let status = player.status();
    assert_eq!(status.state, PlaybackState::Paused);
    assert_eq!(status.track.map(|t| t.id), Some(2));
    assert_eq!((status.index, status.position_ms), (Some(1), 1_500));
    assert_eq!(status.queue, saved);

    // Whatever is done to it in pause, nothing is opened.
    player.seek(500);
    player.set_shuffle(true);
    player.set_shuffle(false);
    player.next();
    player.previous();
    player.seek(1_000);
    std::thread::sleep(Duration::from_millis(200));
    assert!(opened.lock().is_empty());
    let status = player.status();
    assert_eq!(status.track.map(|t| t.id), Some(2));
    assert_eq!(status.position_ms, 1_000);

    player.set_repeat(RepeatMode::Off);
    player.settle(Duration::from_secs(20));
    rx.try_iter().for_each(drop);
    player.toggle();
    // The same track goes on: only the next one is a new one.
    assert_eq!(started_until_the_stop(&rx), [3]);
    assert_eq!(*opened.lock(), [2, 3]);
    // A second of the first, and the whole of the other.
    assert_eq!(capture.frames(), 48_000 + 96_000);
}

#[test]
fn what_is_played_instead_of_a_restored_queue_starts_at_once() {
    let (lib, tracks) = levels(3, 0.5);
    let (player, rx, _capture, opened) = recorded_player(lib, settings(), 4.0);
    let saved = QueueSnapshot {
        tracks: tracks.clone(),
        current: Some(0),
        ..Default::default()
    };
    player.restore(saved, 300);
    player.set_queue(tracks[2..].to_vec(), 0);
    wait_for(&rx, 10, "the stop", is_state(PlaybackState::Stopped));
    assert_eq!(*opened.lock(), [3]);
    // An empty one stops.
    player.restore(QueueSnapshot::default(), 300);
    assert!(player.settle(Duration::from_secs(20)));
    let status = player.status();
    assert_eq!((status.track, status.position_ms), (None, 0));
    assert_eq!(status.state, PlaybackState::Stopped);
}

#[test]
fn a_track_restored_past_its_end_leads_to_the_next() {
    let (lib, tracks) = levels(2, 0.5);
    let (player, rx, capture) = player(lib, settings(), 4.0);
    let saved = QueueSnapshot {
        tracks,
        current: Some(0),
        ..Default::default()
    };
    player.restore(saved, 90_000);
    player.play();
    assert_eq!(started_until_the_stop(&rx), [1, 2]);
    assert_eq!(capture.frames(), 24_000, "the whole of the next one only");
}

#[test]
fn queue_commands_and_volume_events() {
    let lib = Library::new()
        .sine(1, 440.0, RATE, 5.0)
        .sine(2, 440.0, RATE, 5.0)
        .sine(3, 440.0, RATE, 5.0)
        .sine(4, 440.0, RATE, 5.0);
    let (player, rx, _capture) = player(lib, settings(), 1.0);
    player.set_queue(vec![track(1), track(2), track(3), track(4)], 2);
    wait_for(&rx, 10, "track 3", track_changed_to(3));

    player.set_shuffle(true);
    let q = wait_for(
        &rx,
        5,
        "the shuffled queue",
        |e| matches!(e, PlayerEvent::QueueChanged(q) if q.shuffle),
    );
    match q {
        PlayerEvent::QueueChanged(q) => {
            assert_eq!(q.current, Some(0));
            assert_eq!(q.tracks[0].id, 3, "the current track stays");
        }
        _ => unreachable!(),
    }
    player.set_shuffle(false);
    let q = wait_for(
        &rx,
        5,
        "the restored queue",
        |e| matches!(e, PlayerEvent::QueueChanged(q) if !q.shuffle),
    );
    match q {
        PlayerEvent::QueueChanged(q) => {
            let ids: Vec<u64> = q.tracks.iter().map(|t| t.id).collect();
            assert_eq!(ids, vec![1, 2, 3, 4]);
            assert_eq!(q.current, Some(2));
        }
        _ => unreachable!(),
    }

    player.set_volume(0.5);
    wait_for(
        &rx,
        5,
        "the volume",
        |e| matches!(e, PlayerEvent::VolumeChanged { volume, muted: false } if *volume == 0.5),
    );
    player.toggle_mute();
    wait_for(&rx, 5, "the mute", |e| {
        matches!(e, PlayerEvent::VolumeChanged { muted: true, .. })
    });

    player.remove(2); // the current track: the next one plays
    wait_for(&rx, 10, "track 4", track_changed_to(4));
    player.play_next(vec![track(1)]);
    player.next();
    wait_for(&rx, 10, "track 1", track_changed_to(1));
    player.clear_queue();
    wait_for(&rx, 5, "the stop", is_state(PlaybackState::Stopped));
    wait_for(&rx, 5, "no track", |e| {
        matches!(e, PlayerEvent::TrackChanged { track: None, .. })
    });
}

#[test]
fn a_prepared_track_that_is_no_longer_next_is_not_heard() {
    for crossfade_secs in [0.0, 0.3] {
        let (lib, tracks) = levels(3, 3.0);
        let audio = Audio {
            crossfade_secs,
            ..settings()
        };
        let (player, rx, capture, opened) = recorded_player(lib, audio, 1.0);
        player.set_queue(tracks, 0);
        wait_opened(&opened, 2);
        // Held, so that the computer's speed does not matter.
        player.pause();
        player.move_track(2, 1);
        // Out of range, or nowhere: ignored.
        player.move_track(1, 3);
        player.move_track(7, 0);
        player.move_track(1, 1);
        player.play();
        wait_opened(&opened, 3);
        player.clear_upcoming();
        player.append(vec![track(3)]);
        assert_eq!(started_until_the_stop(&rx), [1, 3]);
        let samples = capture.samples();
        if crossfade_secs == 0.0 {
            // Neither the second track, nor a gap, nor track 1 again.
            assert_eq!(heard(&capture), [1, 3]);
            assert_eq!(capture.frames(), 2 * 144_000);
        }
        assert_eq!(player.status().queue.tracks.len(), 2);
        // The start is track 1 alone, the end track 3 alone.
        assert_eq!(heard(&capture).first(), Some(&1));
        assert!((samples[samples.len() - 1] - 0.3).abs() < 0.01);
    }
}

#[test]
fn moves_during_a_crossfade_cut_nothing() {
    let (lib, tracks) = levels(4, 1.5);
    let audio = Audio {
        crossfade_secs: 0.4,
        ..settings()
    };
    let (player, rx, capture) = player(lib, audio, 2.0);
    player.set_queue(tracks, 0);
    // The queue moves on as the fade starts.
    wait_for(
        &rx,
        20,
        "the crossfade",
        |e| matches!(e, PlayerEvent::QueueChanged(q) if q.current == Some(1)),
    );
    player.pause();
    player.move_track(3, 2); // 4 plays next
    player.move_track(0, 3); // the one fading out comes back at the end
    player.move_track(0, 1); // the one fading in moves itself...
    player.move_track(1, 0); // ...and back
    player.play();
    assert_eq!(started_until_the_stop(&rx), [2, 4, 3, 1]);
    let ids: Vec<u64> = player.status().queue.tracks.iter().map(|t| t.id).collect();
    assert_eq!(ids, [2, 4, 3, 1]);
    // Five tracks with at most four whole crossfades: nothing was cut, nor played again.
    let (whole, fade) = (5 * 72_000, 4 * 19_200);
    let frames = capture.frames();
    assert!((whole - fade - 256..=whole).contains(&frames), "{frames}");
}

#[test]
fn clearing_what_comes_next_lets_the_track_end() {
    let (lib, tracks) = levels(3, 2.0);
    let (player, rx, capture, opened) = recorded_player(lib, settings(), 1.0);
    player.set_queue(tracks, 0);
    wait_opened(&opened, 2);
    player.clear_upcoming();
    wait_for(&rx, 10, "the end of the queue", |e| {
        matches!(e, PlayerEvent::EndOfQueue)
    });
    wait_for(&rx, 20, "the stop", is_state(PlaybackState::Stopped));
    assert_eq!(heard(&capture), [1]);
    assert_eq!(capture.frames(), 96_000, "whole, once");
}

#[test]
fn a_track_moved_after_the_last_one_follows_it() {
    // So slow that the end of track 2 is still being heard when the queue has run out.
    let (lib, tracks) = levels(2, 0.1);
    let (slow, rx, _capture) = player(lib, settings(), 0.03);
    slow.set_queue(tracks, 1);
    wait_for(&rx, 10, "track 2", track_changed_to(2));
    std::thread::sleep(Duration::from_millis(200));
    slow.move_track(0, 1);
    let mut stopped = false;
    wait_for(&rx, 30, "track 1", |e| {
        stopped |= matches!(e, PlayerEvent::StateChanged(PlaybackState::Stopped));
        track_changed_to(1)(e)
    });
    assert!(!stopped, "the music goes on");

    // Once it has stopped, moving does not start it again; playing goes on from there.
    let (lib, tracks) = levels(2, 0.3);
    let (player, rx, _capture) = player(lib, settings(), 6.0);
    player.set_queue(tracks, 1);
    wait_for(&rx, 10, "playing", is_state(PlaybackState::Playing));
    wait_for(&rx, 10, "the stop", is_state(PlaybackState::Stopped));
    player.move_track(0, 1);
    wait_for(
        &rx,
        5,
        "the move",
        |e| matches!(e, PlayerEvent::QueueChanged(q) if q.current == Some(0)),
    );
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(player.status().state, PlaybackState::Stopped);
    player.play();
    wait_for(&rx, 10, "track 1", track_changed_to(1));
}
