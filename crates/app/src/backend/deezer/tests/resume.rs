//! What was playing comes back at the next start: the app closed and opened on the same folder.
use super::*;
use dz_player::{PlaybackState, PlayerStatus, QueueSnapshot};
use serde_json::{json, Value};

const SOON: Duration = Duration::from_secs(20);

fn file(dir: &Path) -> PathBuf {
    dir.join("config").join("last-playback.json")
}

fn saved(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(file(dir)).unwrap()).unwrap()
}

/// Starts the app in `dir` without network, on the account `id`.
async fn start(dir: tempfile::TempDir, id: Id) -> Fixture {
    let f = backend_in(dir);
    // Known to be offline already: nothing looks for Deezer here.
    f.backend.shared.online.store(false, Ordering::Release);
    f.backend.shared.start_without_network(saved_arl(), user());
    sign_in(&f, id).await;
    f
}

async fn sign_in(f: &Fixture, id: Id) {
    let account = User { id, ..user() };
    put_back(f.backend.resume.clone(), &account).await;
}

/// Closes the app as the user does.
fn close(f: Fixture) -> tempfile::TempDir {
    f.backend.shutdown();
    f.dir
}

fn status(f: &Fixture) -> PlayerStatus {
    assert!(f.backend.player.settle(SOON));
    f.backend.player.status()
}

fn playing(f: &Fixture) -> Option<Id> {
    status(f).track.map(|t| t.id)
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !done() {
        assert!(start.elapsed() < SOON, "still waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn play(f: &Fixture, tracks: Vec<Track>, start: usize, mix: Option<&str>) {
    let mix = mix.map(str::to_owned);
    let play = PlayerCommand::Play { tracks, start, mix };
    f.backend.player(play).await.unwrap();
}

/// Puts back `queue` as the saved one, `position_ms` in its current track.
fn leave_saved(dir: &Path, queue: &QueueSnapshot, position_ms: u64, mix: Option<&str>) {
    let saved = json!({
        "version": 1, "account": 5, "position_ms": position_ms, "heard_ms": 12_000,
        "mix": mix, "queue": queue,
    });
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(file(dir), saved.to_string()).unwrap();
}

fn queue(ids: std::ops::RangeInclusive<Id>, current: usize) -> QueueSnapshot {
    QueueSnapshot {
        tracks: ids.map(track).collect(),
        current: Some(current),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_downloaded_track_goes_on_where_it_was() {
    let dir = tempfile::tempdir().unwrap();
    download_album(dir.path()).await;
    let f = start(dir, 5).await;
    assert_eq!(playing(&f), None);
    play(&f, album().tracks, 1, None).await;
    until("some music", || status(&f).position_ms >= 300).await;
    f.backend.player(PlayerCommand::TogglePause).await.unwrap();
    let left = status(&f);
    let dir = close(f);

    let f = start(dir, 5).await;
    let back = status(&f);
    assert_eq!(back.state, PlaybackState::Paused);
    assert_eq!((back.index, back.position_ms), (Some(1), left.position_ms));
    assert_eq!(back.queue, left.queue);
    // A window that opens now is told, first of all, that it comes from last time.
    let first: Vec<_> = f.backend.events().take(1).collect().await;
    assert!(matches!(
        first[..],
        [BackendEvent::Resumed { mix: None, .. }]
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(status(&f).position_ms, left.position_ms, "not by itself");

    f.backend.player(PlayerCommand::TogglePause).await.unwrap();
    until("the rest", || {
        status(&f).position_ms >= left.position_ms + 200
    })
    .await;
    assert_eq!(playing(&f), Some(2));
    assert!(f.backend.resume.event().is_none());
}

#[tokio::test]
async fn the_whole_queue_comes_back_and_the_order_from_before_shuffle() {
    let f = start(tempfile::tempdir().unwrap(), 5).await;
    let b = &f.backend;
    play(&f, (1..=30).map(track).collect(), 4, Some("flow")).await;
    b.player(PlayerCommand::SetShuffle(true)).await.unwrap();
    b.player(PlayerCommand::SetRepeat(RepeatMode::All))
        .await
        .unwrap();
    let left = status(&f).queue;
    let f = start(close(f), 5).await;
    let back = status(&f).queue;
    assert_eq!(back, left);
    assert!(back.shuffle && back.repeat == dz_player::RepeatMode::All);
    assert_eq!(f.backend.shared.mix().map(|m| m.id), Some("flow".into()));
    f.backend
        .player(PlayerCommand::SetShuffle(false))
        .await
        .unwrap();
    assert_eq!(status(&f).queue.tracks, queue(1..=30, 4).tracks);
}

#[tokio::test]
async fn the_file_holds_no_token_nor_stream_address() {
    let f = start(tempfile::tempdir().unwrap(), 5).await;
    let song = Track {
        track_token: Some("SECRET-TOKEN".into()),
        ..track(1)
    };
    let episode = dz_core::Episode {
        id: 77,
        title: "Episode".into(),
        podcast_id: 8,
        duration_secs: 3_000,
        stream_url: Some("https://SECRET-ADDRESS/77.mp3".into()),
        ..Default::default()
    };
    let episode = crate::backend::episode_track(&episode, "Show");
    play(&f, vec![song, episode.clone()], 1, None).await;
    f.backend
        .player(PlayerCommand::Seek(600_000))
        .await
        .unwrap();
    let dir = close(f);
    let text = std::fs::read_to_string(file(dir.path())).unwrap();
    assert!(
        text.contains("Episode") && !text.contains("SECRET"),
        "{text}"
    );
    assert!(!text.contains(&saved_arl().arl), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file(dir.path())).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }
    // Still an episode, whose address is asked for on play.
    let f = start(dir, 5).await;
    let back = status(&f);
    let track = back.track.unwrap();
    assert_eq!((track.id, back.position_ms), (episode.id, 600_000));
    let episode = crate::backend::track_episode(&track).unwrap();
    assert_eq!((episode.id, episode.stream_url), (77, None));
}

#[tokio::test]
async fn another_account_gets_nothing_and_the_file_goes() {
    let dir = tempfile::tempdir().unwrap();
    leave_saved(dir.path(), &queue(1..=3, 1), 42_000, None);
    let f = start(dir, 6).await;
    assert_eq!(playing(&f), None);
    assert!(!file(f.dir.path()).exists());
}

#[tokio::test]
async fn signing_out_deletes_it_for_good() {
    let dir = tempfile::tempdir().unwrap();
    leave_saved(dir.path(), &queue(1..=3, 1), 42_000, None);
    let f = start(dir, 5).await;
    assert_eq!(playing(&f), Some(2));
    f.backend.logout().await.unwrap();
    assert!(!file(f.dir.path()).exists());
    assert_eq!(playing(&f), None);
    // Nothing is saved for nobody.
    f.backend.save_playback();
    let dir = close(f);
    assert!(!file(dir.path()).exists());
}

#[tokio::test]
async fn a_session_that_deezer_ended_finds_its_music_again() {
    let dir = tempfile::tempdir().unwrap();
    leave_saved(dir.path(), &queue(1..=3, 1), 42_000, None);
    let f = start(dir, 5).await;
    // As when the session is refused: the app then signs out.
    lock(&f.backend.shared.waiting).take();
    f.backend.logout().await.unwrap();
    assert_eq!(playing(&f), None);
    sign_in(&f, 5).await;
    assert_eq!(playing(&f), Some(2));
    assert_eq!(status(&f).position_ms, 42_000);
}

#[tokio::test]
async fn a_queue_that_was_cleared_does_not_come_back() {
    let dir = tempfile::tempdir().unwrap();
    leave_saved(dir.path(), &queue(1..=1, 0), 42_000, None);
    let f = start(dir, 5).await;
    assert_eq!(playing(&f), Some(1));
    f.backend
        .player(PlayerCommand::RemoveFromQueue(0))
        .await
        .unwrap();
    let dir = close(f);
    assert!(!file(dir.path()).exists());
    let f = start(dir, 5).await;
    assert_eq!(playing(&f), None);
}

#[tokio::test]
async fn an_unusable_file_is_an_empty_player() {
    let good = json!({
        "version": 1, "account": 5, "position_ms": 1_000, "heard_ms": 0, "mix": null,
        "queue": queue(1..=2, 0),
    });
    let mut newer = good.clone();
    newer["version"] = 2.into();
    let cut = good.to_string();
    let cut = &cut[..cut.len() / 2];
    for text in ["", "junk", "{}", "[1, 2]", cut, &newer.to_string()] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(file(dir.path()), text).unwrap();
        let f = start(dir, 5).await;
        assert_eq!(playing(&f), None, "{text}");
        // What plays next takes its place.
        play(&f, vec![track(7)], 0, None).await;
        let dir = close(f);
        assert_eq!(saved(dir.path())["queue"]["tracks"][0]["id"], 7);
    }
}

#[tokio::test]
async fn what_the_user_starts_first_wins() {
    let dir = tempfile::tempdir().unwrap();
    leave_saved(dir.path(), &queue(1..=3, 1), 42_000, Some("flow"));
    let f = backend_in(dir);
    f.backend.shared.online.store(false, Ordering::Release);
    f.backend.shared.start_without_network(saved_arl(), user());
    play(&f, vec![track(9)], 0, None).await;
    sign_in(&f, 5).await;
    assert_eq!(playing(&f), Some(9));
    assert_eq!(f.backend.shared.mix(), None);
    assert!(!f.backend.resume.is_waiting());
    // And it is what is saved.
    let dir = close(f);
    assert_eq!(saved(dir.path())["queue"]["tracks"][0]["id"], 9);
}

#[tokio::test]
async fn a_mix_grows_again_only_once_it_plays() {
    let dir = tempfile::tempdir().unwrap();
    leave_saved(dir.path(), &queue(1..=3, 2), 42_000, Some("flow"));
    let f = start(dir, 5).await;
    let extending = || f.backend.shared.extending.load(Ordering::Acquire);
    assert_eq!(playing(&f), Some(3));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!extending() && f.backend.resume.is_waiting());
    // Without network here, it waits for some; no error meanwhile.
    f.backend.player(PlayerCommand::TogglePause).await.unwrap();
    until("the mix to grow", extending).await;
}

#[tokio::test]
async fn a_track_that_needs_the_network_waits_for_it_in_its_place() {
    let dir = tempfile::tempdir().unwrap();
    leave_saved(dir.path(), &queue(1..=3, 1), 42_000, None);
    let f = start(dir, 5).await;
    let mut events = f.backend.events();
    f.backend.player(PlayerCommand::TogglePause).await.unwrap();
    wait_for(&mut events, |e| match e {
        BackendEvent::Player(PlayerEvent::Playing(true)) => Some(()),
        BackendEvent::Player(PlayerEvent::Error(e)) => panic!("{e}"),
        _ => None,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let now = status(&f);
    assert_eq!(now.state, PlaybackState::Buffering);
    assert_eq!((now.index, now.position_ms), (Some(1), 42_000));
    let dir = close(f);
    assert_eq!(saved(dir.path())["position_ms"], 42_000);
    assert_eq!(saved(dir.path())["heard_ms"], 12_000);
}

#[tokio::test]
async fn a_crash_loses_little() {
    let f = start(tempfile::tempdir().unwrap(), 5).await;
    let dir = f.dir.path().to_owned();
    play(&f, (1..=3).map(track).collect(), 0, None).await;
    until("the first save", || file(&dir).exists()).await;
    f.backend.player(PlayerCommand::JumpTo(2)).await.unwrap();
    f.backend.player(PlayerCommand::TogglePause).await.unwrap();
    f.backend.player(PlayerCommand::Seek(90_000)).await.unwrap();
    until("the position", || saved(&dir)["position_ms"] == 90_000).await;
    // Dropped without being closed.
    let Fixture { backend, dir } = f;
    drop(backend);
    let f = start(dir, 5).await;
    let back = status(&f);
    assert_eq!((back.index, back.position_ms), (Some(2), 90_000));
}

#[tokio::test]
async fn a_track_left_at_its_very_end_starts_over() {
    // Tracks of 180 s.
    for (left, back) in [(179_500, 0), (177_000, 177_000), (900_000, 0)] {
        let dir = tempfile::tempdir().unwrap();
        leave_saved(dir.path(), &queue(1..=3, 1), left, None);
        let f = start(dir, 5).await;
        let status = status(&f);
        assert_eq!((status.index, status.position_ms), (Some(1), back));
        let Some(BackendEvent::Resumed { heard_ms, .. }) = f.backend.resume.event() else {
            panic!("it waits");
        };
        // From the start, it is a new listen.
        assert_eq!(heard_ms, if back == 0 { 0 } else { 12_000 });
    }
}

#[tokio::test]
async fn thousands_of_tracks_come_back() {
    let dir = tempfile::tempdir().unwrap();
    leave_saved(dir.path(), &queue(1..=8_000, 7_000), 42_000, None);
    let size = std::fs::metadata(file(dir.path())).unwrap().len();
    let begin = std::time::Instant::now();
    let f = start(dir, 5).await;
    let back = status(&f);
    eprintln!("{size} bytes came back in {:?}", begin.elapsed());
    assert_eq!((back.index, back.queue.tracks.len()), (Some(7_000), 8_000));
    let begin = std::time::Instant::now();
    f.backend.save_playback();
    eprintln!("saved in {:?}", begin.elapsed());
}
