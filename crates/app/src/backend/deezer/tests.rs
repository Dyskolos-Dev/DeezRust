//! The real backend without an account: no test here reaches Deezer, but for the ignored one.
mod resume;

use super::*;
use dz_core::settings::Language;
use dz_offline::{DownloadManager, FetchError, FetchedAudio, Library, LibraryConfig};
use dz_player::NullOutput;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;

struct Fixture {
    backend: DeezerBackend,
    dir: tempfile::TempDir,
}

fn backend() -> Fixture {
    backend_in(tempfile::tempdir().unwrap())
}

fn backend_in(dir: tempfile::TempDir) -> Fixture {
    let mut settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let path = |name: &str| dir.path().join(name);
    settings.downloads.folder = Some(path("offline"));
    let folders = Folders {
        session: path("session"),
        pictures: path("pictures"),
        offline_key: path("key"),
        updates: path("updates"),
        config: path("config"),
        #[cfg(not(windows))]
        vault: dz_offline::Vault::none(),
    };
    let output = OutputKind::Null(NullOutput::default());
    let backend = DeezerBackend::build(settings, folders, output).unwrap();
    Fixture { backend, dir }
}

fn user() -> User {
    User {
        id: 5,
        name: "Ada".into(),
        ..User::default()
    }
}

fn saved_arl() -> SavedArl {
    SavedArl {
        arl: "abcdef".into(),
        saved: true,
    }
}

/// A second of silence per track, as a WAV file.
struct Silence;

#[async_trait::async_trait]
impl dz_offline::TrackFetcher for Silence {
    async fn fetch(&self, _: &Track, quality: AudioQuality) -> Result<FetchedAudio, FetchError> {
        let data = vec![0u8; 44_100 * 4];
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 2, 0]);
        wav.extend(44_100u32.to_le_bytes());
        wav.extend((44_100u32 * 4).to_le_bytes());
        wav.extend([4, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);
        Ok(FetchedAudio {
            quality,
            size_hint: Some(wav.len() as u64),
            stream: stream::iter([Ok(wav)]).boxed(),
        })
    }
}

fn album() -> Album {
    Album {
        id: 50,
        title: "Album".into(),
        tracks: vec![track(1), track(2)],
        ..Album::default()
    }
}

/// Leaves a library that holds [`album`] where [`backend_in`] looks for it.
async fn download_album(dir: &Path) {
    let library = Library::load(&LibraryConfig::new(dir.join("offline"), dir.join("key")));
    let config = dz_offline::ManagerConfig::default();
    let manager = DownloadManager::new(library.unwrap(), Arc::new(Silence), config).unwrap();
    manager
        .download_album(&album(), AudioQuality::Mp3_320)
        .unwrap();
    let idle = tokio::time::timeout(Duration::from_secs(20), manager.wait_idle());
    idle.await.expect("the downloads end");
    manager.shutdown().await;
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
    let saved = SavedSession {
        state: SessionState::new("abcdef"),
        user: Some(user()),
    };
    store.save(&saved).unwrap();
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

#[tokio::test]
async fn what_is_cleared_from_a_mix_is_remembered_for_that_play_only() {
    let f = backend();
    let shared = &f.backend.shared;
    let queue = |ids: &[Id], current| dz_player::QueueSnapshot {
        tracks: ids.iter().map(|id| track(*id)).collect(),
        current,
        ..Default::default()
    };
    let ids = |tracks: Vec<Track>| tracks.iter().map(|t| t.id).collect::<Vec<_>>();
    // Not a mix: nothing fills the queue again.
    shared.note_cleared(queue(&[1, 2], Some(0)));
    shared.set_mix(Some("flow".into()));
    let mix = shared.mix().unwrap();
    assert!(shared.cleared(&mix).is_empty());
    shared.note_cleared(queue(&[1, 2, 3], Some(0)));
    shared.note_cleared(queue(&[1, 4], Some(0)));
    assert_eq!(ids(shared.cleared(&mix)), [2, 3, 4]);
    shared.set_mix(Some("flow".into()));
    let again = shared.mix().unwrap();
    assert!(shared.cleared(&again).is_empty());
    shared.note_cleared(queue(&[5], None));
    assert_eq!(ids(shared.cleared(&again)), [5]);
}

#[tokio::test]
async fn the_queue_can_be_put_in_another_order() {
    let f = backend();
    let b = &f.backend;
    let mut events = b.events();
    // Nothing plays: without a session, no track opens here.
    b.player.append((1..=4).map(track).collect());
    b.player(PlayerCommand::MoveInQueue { from: 3, to: 0 })
        .await
        .unwrap();
    b.player(PlayerCommand::ClearUpcoming).await.unwrap();
    for expected in [vec![1, 2, 3, 4], vec![4, 1, 2, 3], vec![]] {
        wait_for(&mut events, |e| match e {
            BackendEvent::Player(PlayerEvent::Queue { tracks, .. }) => {
                (tracks.iter().map(|t| t.id).collect::<Vec<_>>() == expected).then_some(())
            }
            _ => None,
        })
        .await;
    }
}

#[test]
fn flow_leads_the_home_page_once() {
    let i18n = I18n::new(Lang::En);
    let sections = with_flow(Vec::new(), i18n);
    assert_eq!(sections.len(), 1);
    assert_eq!(with_flow(sections, i18n).len(), 1);
}

#[tokio::test]
async fn without_network_the_downloads_still_play() {
    let dir = tempfile::tempdir().unwrap();
    download_album(dir.path()).await;
    let f = backend_in(dir);
    let (b, shared) = (&f.backend, &f.backend.shared);
    // Known to be offline already: nothing looks for Deezer here.
    shared.online.store(false, Ordering::Release);
    let signed_in = shared.start_without_network(saved_arl(), user());
    assert!(signed_in.offline && signed_in.user.name == "Ada");

    // What needs Deezer says that the network is missing, not the account.
    assert_eq!(b.home().await.unwrap_err().kind, ErrorKind::Network);
    assert_eq!(b.album(51).await.unwrap_err().kind, ErrorKind::Network);
    let ids = |tracks: &[Track]| tracks.iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(ids(&b.album(50).await.unwrap().tracks), [1, 2]);
    let library = b.offline_library().await.unwrap();
    assert_eq!((library.tracks.len(), library.albums.len()), (2, 1));
    let downloads = shared.offline.downloads();
    assert_eq!(*downloads.tracks, HashSet::from([1, 2]));
    let state = &downloads.get(DownloadKey::Album(50)).unwrap().state;
    assert_eq!(*state, crate::backend::DownloadState::Done);

    let mut events = b.events();
    let play = PlayerCommand::Play {
        tracks: album().tracks,
        start: 0,
        mix: None,
    };
    b.player(play).await.unwrap();
    wait_for(&mut events, |e| match e {
        BackendEvent::Player(PlayerEvent::Position { position_ms, .. }) => {
            (position_ms > 100).then_some(())
        }
        BackendEvent::Player(PlayerEvent::Error(e)) => panic!("{e}"),
        _ => None,
    })
    .await;
}

#[tokio::test]
async fn downloads_wait_for_the_network_and_can_be_undone() {
    let f = backend();
    let (b, shared) = (&f.backend, &f.backend.shared);
    shared.online.store(false, Ordering::Release);
    shared.start_without_network(saved_arl(), user());
    b.download(DownloadTarget::Album(album())).await.unwrap();
    b.download(DownloadTarget::Track(track(9))).await.unwrap();
    let state = |key| {
        let downloads = shared.offline.downloads();
        downloads.get(key).map(|d| d.state.clone())
    };
    use crate::backend::{DownloadState, Hold};
    let (album, alone) = (DownloadKey::Album(50), DownloadKey::Track(9));
    assert_eq!(state(album), Some(DownloadState::Queued));
    assert_eq!(shared.offline.downloads().hold, Some(Hold::Offline));
    assert_eq!(shared.offline.downloads().active(), 2);

    let change = |key, action| b.change_download(key, action);
    change(album, DownloadAction::Pause).await.unwrap();
    assert_eq!(state(album), Some(DownloadState::Paused));
    assert_eq!(state(alone), Some(DownloadState::Queued));
    change(album, DownloadAction::Resume).await.unwrap();
    assert_eq!(state(album), Some(DownloadState::Queued));
    // Nothing of them has come yet: nothing is left.
    change(album, DownloadAction::Cancel).await.unwrap();
    change(alone, DownloadAction::Cancel).await.unwrap();
    assert_eq!(shared.offline.downloads().items, []);
}

#[tokio::test]
async fn the_library_moves_and_empties() {
    let dir = tempfile::tempdir().unwrap();
    download_album(dir.path()).await;
    let f = backend_in(dir);
    let b = &f.backend;
    let moved = f.dir.path().join("elsewhere");
    b.move_offline_library(Some(moved.clone())).await.unwrap();
    assert!(moved.is_dir());
    assert!(b.shared.offline.source(1).is_some());
    // Inside itself: refused, and the library stays usable.
    let nested = b.move_offline_library(Some(moved.join("in"))).await;
    let expected = b.shared.i18n().t("error.offline_folder");
    assert_eq!(nested.unwrap_err().text, expected);
    assert!(b.shared.offline.source(1).is_some());

    b.clear_offline_library().await.unwrap();
    assert_eq!(b.shared.offline.downloads().items, []);
    assert!(b.shared.offline.source(1).is_none());
}

/// Plays GitHub, with version 9.0.0 released. Returns its address.
fn github() -> String {
    const INSTALLER: &str = "pretend this is an installer";
    const SHA256: &str = "6dae31d529ed2af2c31b43c3fcfee944efcb85cb8c4cf91c3ba43aba6f664e25";
    const VERSION: &str = "9.0.0";
    const NAME: &str = "DeezRust-Setup-9.0.0-x64.exe";
    // In the ports of this worker, when it has some.
    let base: Option<u16> = std::env::var("HANGAR_PORT_BASE")
        .ok()
        .and_then(|p| p.parse().ok());
    let mut ports = base.into_iter().flat_map(|base| base..base + 20);
    let listener = ports
        .find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok())
        .unwrap_or_else(|| TcpListener::bind("127.0.0.1:0").unwrap());
    let url = format!("http://{}", listener.local_addr().unwrap());
    let base = url.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (mut request, mut buf) = (Vec::new(), [0u8; 2048]);
            while !request.ends_with(b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            let request = String::from_utf8_lossy(&request);
            let path = request.split(' ').nth(1).unwrap_or_default();
            let body = match path {
                "/installer" => INSTALLER.to_owned(),
                "/sums" => format!("{SHA256}  {NAME}\n"),
                _ => format!(
                    r#"[{{"tag_name":"v{VERSION}","prerelease":false,"body":"What is new",
                    "published_at":"2026-02-01T00:00:00Z","assets":[
                    {{"name":"{NAME}","browser_download_url":"{base}/installer","size":{}}},
                    {{"name":"SHA256SUMS","browser_download_url":"{base}/sums","size":99}}]}}]"#,
                    INSTALLER.len()
                ),
            };
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}", body.len());
            let _ = write!(stream, "{head}\r\nConnection: close\r\n\r\n{body}");
        }
    });
    url
}

#[tokio::test]
async fn updates_are_offered_downloaded_and_skipped() {
    let f = backend();
    let set_auto = |on| f.backend.settings_mut().updates.auto_install = on;
    let path = |name: &str| f.dir.path().join(name);
    let updates = Updates::new(f.backend.shared.clone(), path("u"), path("c"));
    let updates = updates.with_api(&github());
    let (version, notes) = ("9.0.0".to_owned(), "What is new".to_owned());

    set_auto(false);
    updates.check(UpdateChannel::Stable, false).await.unwrap();
    let available = UpdateStatus::Available {
        version: version.clone(),
        notes: notes.clone(),
    };
    assert_eq!(updates.status(), available);
    updates.download().await.unwrap();
    let ready = UpdateStatus::Ready { version, notes };
    assert_eq!(updates.status(), ready);
    // Only with the user's accord.
    assert_eq!(updates.due(), None);
    set_auto(true);
    assert_eq!(updates.due().as_deref(), Some("9.0.0"));

    updates.skip().unwrap();
    assert_eq!(updates.due(), None);
    updates.check(UpdateChannel::Stable, false).await.unwrap();
    assert_eq!(updates.status(), UpdateStatus::UpToDate);
    // Asking for it brings it back.
    updates.check(UpdateChannel::Stable, true).await.unwrap();
    assert_eq!(updates.status(), ready);
    assert_eq!(updates.due().as_deref(), Some("9.0.0"));
}

#[tokio::test]
async fn an_unreachable_github_is_said_in_the_users_words() {
    let f = backend();
    let path = |name: &str| f.dir.path().join(name);
    let updates = Updates::new(f.backend.shared.clone(), path("u"), path("c"));
    // The discard port: nobody answers.
    let updates = updates.with_api("http://127.0.0.1:9");
    let error = updates.check(UpdateChannel::Stable, true).await;
    let expected = f.backend.shared.i18n().t("updates.unreachable");
    assert_eq!(error.unwrap_err().text, expected);
    assert_eq!(updates.status(), UpdateStatus::Failed(expected.into()));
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
