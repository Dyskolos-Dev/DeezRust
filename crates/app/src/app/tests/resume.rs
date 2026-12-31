//! What was playing last time, back in pause: for the app, not a listen until it plays.
use super::*;
use crate::stats::Period;

fn player(event: PlayerEvent) -> Message {
    Message::Backend(BackendEvent::Player(event))
}

fn position(ms: u64) -> Message {
    player(PlayerEvent::Position {
        position_ms: ms,
        duration_ms: 200_000,
    })
}

/// An app where a track of 200 s is back at `at`, of which `heard_ms` were heard.
async fn resumed(mix: Option<&str>, at: u64, heard_ms: u64) -> (App, Track) {
    let mut app = logged_in(Settings::default()).await;
    // What the mock started with is done with.
    send(&mut app, player(PlayerEvent::TrackChanged(None))).await;
    let track = Track {
        duration_secs: 200,
        ..app.playback.queue[0].clone()
    };
    let mix = mix.map(str::to_owned);
    let event = BackendEvent::Resumed { mix, heard_ms };
    send(&mut app, Message::Backend(event)).await;
    let changed = PlayerEvent::TrackChanged(Some(Box::new(track.clone())));
    send(&mut app, player(changed)).await;
    send(&mut app, position(at)).await;
    send(&mut app, player(PlayerEvent::Playing(false))).await;
    (app, track)
}

async fn hear(app: &mut App, from: u64, to: u64) {
    send(app, player(PlayerEvent::Playing(true))).await;
    for at in (from..=to).step_by(250) {
        send(app, position(at)).await;
    }
}

/// The track is over: the plays, skips and seconds recorded.
async fn end(app: &mut App) -> (u64, u64, u64) {
    send(app, player(PlayerEvent::TrackChanged(None))).await;
    let report = stats_report(app, Period::All).await;
    (report.plays, report.skips, report.seconds)
}

#[tokio::test]
async fn it_shows_in_pause_where_it_was() {
    let (app, track) = resumed(None, 42_000, 20_000).await;
    assert_eq!(app.playback.track, Some(track));
    assert_eq!(app.playback.position_ms, 42_000);
    assert!(!app.playback.playing && !app.flow_queue);
}

#[tokio::test]
async fn flow_is_known_again_as_what_feeds_the_queue() {
    let flow = dz_deezer::mix::flow_mix().id;
    let (mut app, _) = resumed(Some(&flow), 42_000, 0).await;
    assert!(app.flow_queue);
    hear(&mut app, 42_000, 80_000).await;
    assert_eq!(end(&mut app).await.0, 1);
    let csv = app.stats.recorder.clone().csv().await.unwrap();
    assert!(csv.lines().nth(1).unwrap().contains(",flow,"), "{csv}");
}

#[tokio::test]
async fn coming_back_is_not_a_listen() {
    let (mut app, _) = resumed(None, 42_000, 20_000).await;
    // Left without having been played.
    assert_eq!(end(&mut app).await, (0, 0, 0));
}

#[tokio::test]
async fn a_listen_cut_by_a_restart_counts_once() {
    // 20 s before, 15 s after.
    let (mut app, _) = resumed(None, 42_000, 20_000).await;
    hear(&mut app, 42_000, 57_000).await;
    assert_eq!(end(&mut app).await, (1, 0, 35));

    // It had counted before the restart: only the time heard grows.
    let (mut app, track) = resumed(None, 42_000, 40_000).await;
    let before = crate::stats::store::Play {
        seconds: 40,
        ..crate::stats::store::Play::of(&track, crate::stats::unix_now() - 600, "album", false)
    };
    app.stats
        .recorder
        .note(crate::stats::listening::Note::Play(before));
    hear(&mut app, 42_000, 82_000).await;
    assert_eq!(end(&mut app).await, (1, 0, 80));
}

#[test]
fn a_listen_starts_when_play_is_pressed() {
    use crate::stats::listening::{Listening, Note};
    let track = Track {
        duration_secs: 200,
        ..titled(1, "Back")
    };
    let mut listening = Listening::default();
    listening.start(&track, "other", false, 1_000);
    listening.goes_on(29_000);
    listening.playing(false);
    listening.position(42_000, 200_000, 1_000);
    listening.playing(true);
    listening.begins(true, 5_000);
    listening.position(42_000, 200_000, 5_000);
    let notes = listening.position(43_500, 200_000, 5_001);
    let [Note::Play(play)] = notes.as_slice() else {
        panic!("{notes:?}");
    };
    assert_eq!((play.ts, play.offline, play.seconds), (5_000, true, 30));
}
