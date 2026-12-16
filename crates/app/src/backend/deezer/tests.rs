//! The real backend without an account: no test here reaches Deezer, but for the ignored one.
use super::*;
use dz_core::settings::Language;
use dz_player::NullOutput;

struct Fixture {
    backend: DeezerBackend,
    _dir: tempfile::TempDir,
}

fn backend() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let backend = DeezerBackend::build(
        settings,
        SessionStore::new(dir.path().join("session")),
        dir.path().join("pictures"),
        OutputKind::Null(NullOutput::default()),
    )
    .unwrap();
    Fixture { backend, _dir: dir }
}

fn track(id: Id) -> Track {
    Track {
        id,
        title: format!("Track {id}"),
        readable: true,
        duration_secs: 180,
        ..Track::default()
    }
}

/// The first event that `pick` accepts.
async fn wait_for<T>(
    events: &mut BoxStream<'static, BackendEvent>,
    pick: impl Fn(BackendEvent) -> Option<T>,
) -> T {
    let found = async {
        loop {
            let event = events.next().await.expect("the stream goes on");
            if let Some(found) = pick(event) {
                return found;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), found)
        .await
        .expect("the event comes")
}

#[tokio::test]
async fn without_a_session_calls_say_so() {
    let f = backend();
    let error = f.backend.home().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::SignedOut);
    let error = f.backend.favourite_tracks().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::SignedOut);
    if std::env::var_os("DEEZER_ARL").is_none() {
        assert_eq!(f.backend.restore_session().await, Ok(None));
    }
}

#[tokio::test]
async fn a_malformed_arl_is_refused_and_not_saved() {
    let f = backend();
    // Refused before anything is sent.
    let error = f.backend.login_with_arl("not an arl".into()).await;
    let expected = f.backend.shared.i18n().t("error.arl_invalid");
    assert_eq!(error.unwrap_err().text, expected);
    assert_eq!(f.backend.shared.store.load(), None);
}

#[tokio::test]
async fn logging_out_forgets_the_session_and_stops() {
    let f = backend();
    let store = &f.backend.shared.store;
    store.save(&SessionState::new("abcdef")).unwrap();
    f.backend
        .player(PlayerCommand::Enqueue(vec![track(1)]))
        .await
        .unwrap();
    f.backend.logout().await.unwrap();
    assert_eq!(f.backend.shared.store.load(), None);
    let mut events = f.backend.events();
    let queue = wait_for(&mut events, |e| match e {
        BackendEvent::Player(PlayerEvent::Queue { tracks, .. }) if tracks.is_empty() => Some(()),
        _ => None,
    });
    queue.await;
}

#[tokio::test]
async fn a_track_that_cannot_be_opened_is_reported_in_the_users_words() {
    let f = backend();
    let mut events = f.backend.events();
    let play = PlayerCommand::Play {
        tracks: vec![track(7)],
        start: 0,
        mix: None,
    };
    f.backend.player(play).await.unwrap();
    let text = wait_for(&mut events, |e| match e {
        BackendEvent::Player(PlayerEvent::Error(text)) => Some(text),
        _ => None,
    })
    .await;
    let reason = f.backend.shared.i18n().t("account.signed_out");
    assert!(text.contains("Track 7") && text.contains(reason), "{text}");
}

#[tokio::test]
async fn a_new_subscriber_gets_the_whole_state() {
    let f = backend();
    f.backend
        .player(PlayerCommand::SetVolume(0.3))
        .await
        .unwrap();
    f.backend
        .player(PlayerCommand::SetRepeat(RepeatMode::All))
        .await
        .unwrap();
    // The player takes commands on its own thread.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let events: Vec<_> = f.backend.events().take(8).collect().await;
    let has = |wanted: BackendEvent| assert!(events.contains(&wanted), "{wanted:?}: {events:?}");
    has(BackendEvent::Player(PlayerEvent::Volume(0.3)));
    has(BackendEvent::Player(PlayerEvent::Repeat(RepeatMode::All)));
    has(BackendEvent::Player(PlayerEvent::TrackChanged(None)));
    has(BackendEvent::Player(PlayerEvent::Playing(false)));
    has(BackendEvent::Online(true));
}

#[tokio::test]
async fn settings_apply_at_once() {
    let f = backend();
    let mut settings = Settings {
        language: Language::French,
        ..Settings::default()
    };
    settings.audio.streaming_quality = AudioQuality::Flac;
    f.backend.apply_settings(settings).await.unwrap();
    assert_eq!(f.backend.shared.quality(), AudioQuality::Flac);
    assert_eq!(f.backend.shared.language(), "fr");
}

#[tokio::test]
async fn one_play_of_a_mix_is_not_another() {
    let f = backend();
    let shared = &f.backend.shared;
    shared.set_mix(Some("flow".into()));
    let first = shared.mix();
    shared.set_mix(Some("flow".into()));
    assert_ne!(shared.mix(), first);
    shared.set_mix(None);
    assert_eq!(shared.mix(), None);
}

#[test]
fn flow_leads_the_home_page_once() {
    let i18n = I18n::new(Lang::En);
    let sections = with_flow(Vec::new(), i18n);
    assert_eq!(sections.len(), 1);
    assert_eq!(with_flow(sections, i18n).len(), 1);
}

/// `DEEZER_ARL=… cargo test -p deezrust live -- --ignored`: signs in, browses, and plays Flow
/// into a silent output. Changes nothing on the account (too short to count as a listen).
#[tokio::test]
#[ignore = "needs DEEZER_ARL and the network"]
async fn live_browse_and_play() {
    let f = backend();
    let b = &f.backend;
    let user = b.restore_session().await.unwrap();
    assert!(user.is_some(), "DEEZER_ARL is not set");
    assert!(!b.home().await.unwrap().is_empty());
    assert!(!b.explore().await.unwrap().is_empty());
    let found = b.search("daft punk".into()).await.unwrap();
    let album = b.album(found.albums[0].id).await.unwrap();
    assert!(!album.tracks.is_empty());
    assert!(!b
        .artist(found.artists[0].id)
        .await
        .unwrap()
        .albums
        .is_empty());
    let cover = b.picture(album.cover.clone(), 112).await.unwrap();
    assert_eq!(cover.pixels.len() as u32, cover.width * cover.height * 4);
    b.favourite_tracks().await.unwrap();
    b.library_playlists().await.unwrap();
    b.history().await.unwrap();

    let mix = MixKind::parse("flow").unwrap().id();
    let tracks = b.mix(mix.clone()).await.unwrap();
    let count = tracks.len();
    let start = count - 1;
    let mut events = b.events();
    let play = PlayerCommand::Play {
        tracks,
        start,
        mix: Some(mix),
    };
    b.player(play).await.unwrap();
    wait_for(&mut events, |e| match e {
        BackendEvent::Player(PlayerEvent::Position { position_ms, .. }) if position_ms > 2_000 => {
            Some(())
        }
        BackendEvent::Player(PlayerEvent::Error(e)) => panic!("{e}"),
        _ => None,
    })
    .await;
    // Started on its last track: the mix goes on by itself.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(b.player.status().queue.tracks.len() > count);
}
