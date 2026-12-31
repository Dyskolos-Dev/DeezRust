//! The phone remote, on a server of the tests' own: no port, no network.
mod party;

use super::*;
use crate::app::remote::{Link, Problem, Slot, Started, Status};
use crate::pages::settings::PORT_INPUT;
use dz_core::settings::Remote as RemoteSettings;
use dz_remote::{
    Address, Answer, Command as Ask, Config, Device, Pairing, Place, Query, Repeat, Request,
    Source, StartError, State,
};
use std::sync::Mutex;
use tokio::sync::{mpsc, oneshot};

const EXPIRES: Duration = Duration::from_secs(120);

/// What the servers were told, all of them together.
#[derive(Default)]
struct Told {
    configs: Vec<Config>,
    /// The servers there now.
    open: usize,
    published: Vec<State>,
    invited: Vec<Option<Address>>,
    cancelled: usize,
    language: dz_remote::Language,
    addresses: Vec<Address>,
    devices: Vec<Device>,
    /// The next start fails so.
    refuse: Option<StartError>,
    /// The parties started and ended.
    parties: Vec<bool>,
    sent_away: Vec<String>,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Told>>);

impl Fake {
    fn told(&self) -> std::sync::MutexGuard<'_, Told> {
        self.0.lock().unwrap()
    }

    fn last(&self) -> State {
        self.told().published.last().expect("published").clone()
    }
}

struct FakeServer {
    fake: Fake,
    /// Kept, as the real one does: the app waits for more.
    _requests: mpsc::UnboundedSender<Request>,
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.fake.told().open -= 1;
    }
}

impl Link for FakeServer {
    fn publish(&self, state: State) {
        self.fake.told().published.push(state);
    }
    fn addresses(&self) -> Vec<Address> {
        self.fake.told().addresses.clone()
    }
    fn invite(&self, address: Option<&Address>) -> Result<Pairing, StartError> {
        let mut told = self.fake.told();
        told.invited.push(address.cloned());
        let address = address.ok_or(StartError::NoNetwork)?;
        Ok(Pairing {
            url: format!(
                "http://{}:47800/#code-of-the-tests-{}",
                address.ip,
                told.invited.len()
            ),
            expires_at: Instant::now() + EXPIRES,
        })
    }
    fn cancel_invitation(&self) {
        self.fake.told().cancelled += 1;
    }
    fn devices(&self) -> Vec<Device> {
        self.fake.told().devices.clone()
    }
    fn remove(&self, id: &str) {
        self.fake.told().devices.retain(|d| d.id != id);
    }
    fn set_language(&self, language: dz_remote::Language) {
        self.fake.told().language = language;
    }
    fn start_party(&self) -> bool {
        self.fake.told().parties.push(true);
        true
    }
    fn end_party(&self) {
        self.fake.told().parties.push(false);
    }
    fn party_url(&self, address: &Address) -> Option<String> {
        Some(format!("http://{}:47800/soiree#party-code", address.ip))
    }
    fn send_away(&self, guest: &str) {
        self.fake.told().sent_away.push(guest.into());
    }
}

fn address(last: u8, interface: &str) -> Address {
    Address {
        ip: [192, 168, 1, last].into(),
        interface: interface.into(),
    }
}

fn phone(id: &str, name: &str, connected: bool) -> Device {
    Device {
        id: id.into(),
        name: name.into(),
        paired_at: 1_000,
        last_seen: crate::stats::unix_now() as u64 - 3 * 3_600,
        connected,
    }
}

fn with_fake(app: &mut App) -> Fake {
    let fake = Fake::default();
    fake.told().addresses = vec![address(20, "Wi-Fi")];
    let servers = fake.clone();
    app.remote.start_with(Arc::new(move |config| {
        let fake = servers.clone();
        Box::pin(async move {
            let mut told = fake.told();
            told.configs.push(config);
            if let Some(e) = told.refuse.take() {
                return Err(e);
            }
            told.open += 1;
            drop(told);
            let (sender, receiver) = mpsc::unbounded_channel();
            let server: Box<dyn Link> = Box::new(FakeServer {
                fake,
                _requests: sender,
            });
            let started: Started = Ok((server, receiver));
            started
        })
    }));
    fake
}

fn turn(on: bool) -> Message {
    Message::Settings(SettingsMsg::RemoteEnabled(on))
}

fn remote(msg: RemoteMsg) -> Message {
    Message::Remote(msg)
}

/// Signed in, the remote on.
async fn remote_app(settings: Settings) -> (App, Fake) {
    let mut app = logged_in(settings).await;
    let fake = with_fake(&mut app);
    send(&mut app, turn(true)).await;
    assert_eq!(app.remote.status, Status::On);
    (app, fake)
}

/// The generation of the only server started: these tests never restart it.
async fn ask(app: &mut App, request: Request) {
    send(app, remote(RemoteMsg::Request(2, Slot::new(request)))).await;
    sync(app).await;
}

async fn command(app: &mut App, command: Ask) {
    ask(app, Request::Command(command)).await;
}

async fn query(app: &mut App, query: Query) -> Answer {
    let (reply, answer) = oneshot::channel();
    ask(app, Request::Query { query, reply }).await;
    answer.await.expect("an answer")
}

#[test]
fn the_default_port_is_the_servers() {
    assert_eq!(RemoteSettings::DEFAULT_PORT, dz_remote::DEFAULT_PORT);
}

#[tokio::test]
async fn the_server_follows_the_settings() {
    let mut app = logged_in(Settings::default()).await;
    let fake = with_fake(&mut app);
    // Off, whatever else changes: nothing starts.
    let start = app.apply_remote();
    settle(&mut app, start).await;
    send(&mut app, Message::Settings(SettingsMsg::CompactLists(true))).await;
    assert!(fake.told().configs.is_empty());
    assert_eq!(app.remote.status, Status::Off);

    send(&mut app, turn(true)).await;
    assert_eq!(app.remote.status, Status::On);
    let config = fake.told().configs[0].clone();
    assert_eq!(config.port, dz_remote::DEFAULT_PORT);
    assert!(config
        .devices_file
        .starts_with(dz_core::paths::config_dir()));
    assert!(!config.computer.is_empty());
    // Another setting leaves it alone.
    send(&mut app, Message::Settings(SettingsMsg::Gapless(false))).await;
    assert_eq!(fake.told().configs.len(), 1);

    // The language follows without a restart.
    for (language, shown) in [
        (Language::English, dz_remote::Language::English),
        (Language::French, dz_remote::Language::French),
    ] {
        send(&mut app, Message::Settings(SettingsMsg::Language(language))).await;
        assert_eq!(fake.told().language, shown);
    }

    // Another port: the old server goes, and what still comes from it is dropped.
    send(&mut app, remote(RemoteMsg::PortInput("50x000".into()))).await;
    send(&mut app, remote(RemoteMsg::SubmitPort)).await;
    assert_eq!(app.settings.remote.port, 50_000);
    assert_eq!(fake.told().configs[1].port, 50_000);
    assert_eq!(fake.told().open, 1);
    let volume = app.playback.volume;
    command(&mut app, Ask::SetVolume(0.1)).await;
    assert_eq!(app.playback.volume, volume);
    // Not a port: nothing happens.
    for wrong in ["", "80", "70000"] {
        send(&mut app, remote(RemoteMsg::PortInput(wrong.into()))).await;
        send(&mut app, remote(RemoteMsg::SubmitPort)).await;
        assert_eq!(app.settings.remote.port, 50_000);
        assert!(app.remote.port_wrong, "the settings say why");
    }
    send(&mut app, remote(RemoteMsg::PortInput("5000".into()))).await;
    assert!(!app.remote.port_wrong, "not while typing");

    // Turned off while it starts: what starts is closed at once.
    send(&mut app, turn(false)).await;
    assert_eq!(
        (fake.told().open, app.remote.status.clone()),
        (0, Status::Off)
    );
    let starting = app.update(turn(true));
    send(&mut app, turn(false)).await;
    settle(&mut app, starting).await;
    assert_eq!(
        (fake.told().open, app.remote.status.clone()),
        (0, Status::Off)
    );

    send(&mut app, turn(true)).await;
    assert_eq!(fake.told().open, 1);
    let _exit = app.quit();
    assert_eq!(fake.told().open, 0);
}

#[tokio::test]
async fn a_server_that_cannot_start_says_why_and_is_tried_again() {
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    let fake = with_fake(&mut app);
    send(&mut app, Message::Navigate(Route::Settings)).await;
    send(&mut app, Message::SettingsSection(SettingsSection::Phone)).await;
    let taken = "Port 47800 is already used by another program.";
    let shows = |app: &App, text: &str| simulate(app).find(text.to_owned()).is_ok();

    fake.told().refuse = Some(StartError::PortTaken(47_800));
    send(&mut app, turn(true)).await;
    assert_eq!(
        app.remote.status,
        Status::Failed(Problem::PortTaken(47_800))
    );
    assert!(shows(&app, taken));
    assert!(!shows(&app, "Show the QR code"));
    // By itself, silently; then because the user asks.
    fake.told().refuse = Some(StartError::PortTaken(47_800));
    let retry = app.update(remote(RemoteMsg::Retry(false)));
    assert!(shows(&app, taken));
    settle(&mut app, retry).await;
    assert!(shows(&app, taken));
    fake.told().refuse = Some(StartError::NoNetwork);
    send(&mut app, remote(RemoteMsg::Retry(true))).await;
    assert!(shows(
        &app,
        "This computer is not connected to any network."
    ));
    send(&mut app, remote(RemoteMsg::Retry(false))).await;
    assert_eq!(app.remote.status, Status::On);
    assert!(shows(&app, "Show the QR code"));
    // Nothing to retry any more.
    send(&mut app, remote(RemoteMsg::Retry(false))).await;
    assert_eq!(fake.told().configs.len(), 4);
}

#[tokio::test]
async fn the_phone_gets_what_changed_and_nothing_of_the_session() {
    let (mut app, fake) = remote_app(Settings::default()).await;
    let state = fake.last();
    assert_eq!(
        state.track.as_ref().map(|t| t.id),
        Some(app.playback.queue[0].id)
    );
    assert_eq!(state.queue.len(), app.playback.queue.len());
    assert!(state.signed_in && state.online && !state.muted);
    assert_eq!(state.accent, theme::to_hex(app.accent()));

    // Nothing new, nothing sent; the position alone keeps the same queue.
    let sent = fake.told().published.len();
    send(&mut app, Message::Navigate(Route::Albums)).await;
    assert_eq!(fake.told().published.len(), sent);
    let position = |position_ms| {
        Message::Backend(BackendEvent::Player(PlayerEvent::Position {
            position_ms,
            duration_ms: 200_000,
        }))
    };
    send(&mut app, position(61_000)).await;
    assert_eq!(fake.told().published.len(), sent + 1);
    let moved = fake.last();
    assert_eq!(moved.position_ms, 61_000);
    assert!(Arc::ptr_eq(&moved.queue, &state.queue));

    // Hidden in the tray too.
    app.main_hidden = true;
    send(&mut app, position(62_000)).await;
    assert_eq!(fake.last().position_ms, 62_000);

    // The tokens stay here, those of the episodes' streams too.
    let secret = |t: &Track| Track {
        track_token: Some("https://secret.example/token".into()),
        ..t.clone()
    };
    let tracks: Vec<Track> = app.playback.queue.iter().map(secret).collect();
    let playing = PlayerEvent::TrackChanged(Some(Box::new(tracks[1].clone())));
    let queue = PlayerEvent::Queue {
        tracks,
        index: Some(1),
    };
    for event in [queue, playing] {
        send(&mut app, Message::Backend(BackendEvent::Player(event))).await;
    }
    let state = fake.last();
    assert_eq!(state.index, Some(1));
    assert!(state
        .queue
        .iter()
        .chain(&state.track)
        .all(|t| t.track_token.is_none()));
    assert!(app.playback.queue[1].track_token.is_some());

    // Muted: the volume that comes back.
    let volume = app.playback.volume;
    send(&mut app, Message::ToggleMute).await;
    assert_eq!((fake.last().muted, fake.last().volume), (true, volume));

    send(&mut app, Message::Backend(BackendEvent::Online(false))).await;
    assert!(!fake.last().online);
    send(&mut app, Message::Login(LoginMsg::Logout)).await;
    assert!(!fake.last().signed_in);
}

#[tokio::test]
async fn the_phone_drives_the_player() {
    let (mut app, fake) = remote_app(Settings::default()).await;
    assert!(!app.playback.playing);
    command(&mut app, Ask::Pause).await;
    assert!(!app.playback.playing, "already paused");
    command(&mut app, Ask::Play).await;
    assert!(app.playback.playing);
    command(&mut app, Ask::Play).await;
    assert!(app.playback.playing, "already playing");
    command(&mut app, Ask::TogglePause).await;
    assert!(!app.playback.playing);
    command(&mut app, Ask::Next).await;
    assert_eq!(app.playback.index, Some(1));
    command(&mut app, Ask::Previous).await;
    assert_eq!(app.playback.index, Some(0));

    // Out of range: as far as it goes.
    command(&mut app, Ask::Seek(30_000)).await;
    assert_eq!(app.playback.position_ms, 30_000);
    command(&mut app, Ask::Seek(u64::MAX)).await;
    assert_eq!(app.playback.position_ms, app.playback.duration_ms);
    command(&mut app, Ask::SetVolume(7.0)).await;
    assert_eq!(app.playback.volume, 1.0);
    command(&mut app, Ask::SetVolume(f32::NAN)).await;
    assert_eq!(app.playback.volume, 1.0);
    command(&mut app, Ask::SetVolume(0.4)).await;
    assert_eq!(app.settings.audio.volume, 0.4, "remembered as from here");

    command(&mut app, Ask::SetMuted(true)).await;
    command(&mut app, Ask::SetMuted(true)).await;
    assert_eq!((app.playback.volume, fake.last().volume), (0.0, 0.4));
    command(&mut app, Ask::SetMuted(false)).await;
    assert_eq!(app.playback.volume, 0.4);
    // At zero, muting does not make it audible.
    command(&mut app, Ask::SetVolume(0.0)).await;
    command(&mut app, Ask::SetMuted(true)).await;
    assert_eq!(app.playback.volume, 0.0);

    command(&mut app, Ask::SetShuffle(true)).await;
    assert!(app.playback.shuffle);
    command(&mut app, Ask::SetRepeat(Repeat::One)).await;
    assert_eq!(app.playback.repeat, RepeatMode::One);
    assert_eq!(fake.last().repeat, Repeat::One);

    let track = app.playback.track.clone().unwrap();
    let loved = app.favourite_ids.contains(&track.id);
    for on in [!loved, !loved, loved] {
        command(&mut app, Ask::SetFavourite(track.id, on)).await;
        assert_eq!(app.favourite_ids.contains(&track.id), on);
        assert_eq!(fake.last().favourite, on);
    }
}

#[tokio::test]
async fn a_stale_index_or_an_unknown_id_does_nothing() {
    let (mut app, _fake) = remote_app(Settings::default()).await;
    let queue = ids(&app);
    let (loved, playing) = (app.favourite_ids.clone(), app.playback.index);
    let unknown = 987_654_321;
    let wrong = (0..queue.len())
        .find(|i| queue[*i] != queue[3])
        .expect("another track");
    for ask in [
        Ask::JumpTo {
            index: wrong,
            track: queue[3],
        },
        Ask::JumpTo {
            index: usize::MAX,
            track: queue[3],
        },
        Ask::RemoveFromQueue {
            index: wrong,
            track: queue[3],
        },
        Ask::PlayNext(unknown),
        Ask::Enqueue(unknown),
        Ask::SetFavourite(unknown, true),
        Ask::Start(Source::Track(unknown)),
        Ask::Start(Source::Album(unknown)),
        Ask::Start(Source::Playlist(unknown)),
        Ask::Start(Source::Artist(unknown)),
        Ask::StartAt {
            source: Source::Album(unknown),
            track: queue[3],
        },
    ] {
        command(&mut app, ask.clone()).await;
        assert_eq!(ids(&app), queue, "{ask:?}");
        assert_eq!(app.playback.index, playing, "{ask:?}");
        assert_eq!(app.favourite_ids, loved, "{ask:?}");
        assert!(app.toasts.is_empty(), "{ask:?}");
    }

    let (index, track) = (3, queue[3]);
    command(&mut app, Ask::JumpTo { index, track }).await;
    assert_eq!(app.playback.index, Some(3));
    let (index, track) = (5, queue[5]);
    command(&mut app, Ask::RemoveFromQueue { index, track }).await;
    assert_eq!(app.playback.queue.len(), queue.len() - 1);
    // Tapped twice: the entry is no longer that one.
    if app.playback.queue[5].id != track {
        command(&mut app, Ask::RemoveFromQueue { index, track }).await;
        assert_eq!(app.playback.queue.len(), queue.len() - 1);
    }

    // Signed out: nothing at all.
    send(&mut app, Message::Login(LoginMsg::Logout)).await;
    command(&mut app, Ask::Play).await;
    assert!(!app.playback.playing);
    assert!(matches!(
        query(&mut app, Query::Library).await,
        Answer::Failed(_)
    ));
}

fn ids(app: &App) -> Vec<Id> {
    app.playback.queue.iter().map(|t| t.id).collect()
}

/// Gives an order; its answer comes once the queue was told, by `sync`.
fn order(app: &mut App, command: Ask) -> oneshot::Receiver<bool> {
    let (reply, done) = oneshot::channel();
    let request = Request::Order { command, reply };
    // What it returns only waits for a player that would not answer.
    let _ = app.update(remote(RemoteMsg::Request(2, Slot::new(request))));
    done
}

async fn ordered(app: &mut App, command: Ask) -> bool {
    let mut done = order(app, command);
    sync(app).await;
    done.try_recv().expect("an answer")
}

/// Eight different tracks, the third one playing.
async fn queue_app() -> (App, Fake, Vec<Id>) {
    let (mut app, fake) = remote_app(Settings::default()).await;
    let mut seen = HashSet::new();
    let mut tracks = app.backend.favourite_tracks().await.unwrap();
    tracks.retain(|t| seen.insert(t.id));
    tracks.truncate(8);
    assert_eq!(tracks.len(), 8);
    let play = PlayerCommand::Play {
        tracks,
        start: 2,
        mix: None,
    };
    send(&mut app, Message::Player(play)).await;
    sync(&mut app).await;
    let ids = ids(&app);
    (app, fake, ids)
}

#[tokio::test]
async fn a_phone_puts_the_queue_in_another_order() {
    let (mut app, fake, q) = queue_app().await;
    let place = |index: usize, to| Ask::MoveInQueue {
        index,
        track: q[index],
        to,
    };
    let after = |index: usize| Place::After {
        index,
        track: q[index],
    };
    assert!(ordered(&mut app, place(6, Place::Next)).await);
    let now = [q[0], q[1], q[2], q[6], q[3], q[4], q[5], q[7]];
    assert_eq!(ids(&app), now);
    assert_eq!(app.playback.index, Some(2));
    let told: Vec<Id> = fake.last().queue.iter().map(|t| t.id).collect();
    assert_eq!(told, now, "published before the answer");
    // Given on the queue from before: the entry, then its neighbour, is another one.
    assert!(!ordered(&mut app, place(5, Place::Last)).await);
    assert!(!ordered(&mut app, place(7, after(4))).await);
    // Nor the track playing.
    assert!(!ordered(&mut app, place(2, Place::Last)).await);
    assert_eq!(ids(&app), now);
    assert!(ordered(&mut app, place(7, after(2))).await);
    assert_eq!(ids(&app)[3], q[7]);
    // There already: done, without a word to the player.
    assert!(ordered(&mut app, place(1, after(0))).await);

    let index = app.playback.index.unwrap();
    let playing = Some((index, ids(&app)[index]));
    for (playing, total) in [(playing, 9), (None, 8), (Some((3, q[7])), 8)] {
        let clear = Ask::ClearUpcoming { playing, total };
        assert!(!ordered(&mut app, clear).await);
    }
    let track = app.playback.track.clone();
    let clear = Ask::ClearUpcoming { playing, total: 8 };
    assert!(ordered(&mut app, clear).await);
    assert_eq!(app.playback.queue.len(), index + 1);
    assert_eq!(app.playback.track, track, "it goes on");
}

/// Two phones and the computer, all at once: the app hears of a change after the player made it.
#[tokio::test]
async fn orders_wait_for_the_queue_they_go_by() {
    let (mut app, _fake, q) = queue_app().await;
    let remove = |index: usize, track| Ask::RemoveFromQueue { index, track };
    let mut first = order(&mut app, remove(3, q[3]));
    // Seen on the queue from before: the player has another track there by now.
    let mut stale = order(&mut app, remove(5, q[5]));
    let jump = Ask::JumpTo {
        index: 6,
        track: q[7],
    };
    let mut right = order(&mut app, jump);
    assert_eq!(ids(&app), q, "not told yet");
    assert!(first.try_recv().is_err() && stale.try_recv().is_err());
    sync(&mut app).await;
    sync(&mut app).await;
    assert_eq!(first.try_recv(), Ok(true));
    assert_eq!(stale.try_recv(), Ok(false));
    assert_eq!(right.try_recv(), Ok(true));
    let left: Vec<Id> = q.iter().copied().filter(|id| *id != q[3]).collect();
    assert_eq!(ids(&app), left);
    assert_eq!(app.playback.index, Some(6));

    // Moved here, at the same moment.
    let here = PlayerCommand::MoveInQueue { from: 0, to: 5 };
    let _ = app.update(Message::Player(here));
    let mut stale = order(&mut app, remove(1, left[1]));
    sync(&mut app).await;
    assert_eq!(stale.try_recv(), Ok(false));
    assert_eq!(app.playback.queue.len(), left.len());

    // A player that says nothing: what waits goes on all the same.
    let queue = ids(&app);
    let here = PlayerCommand::MoveInQueue { from: 0, to: 1 };
    app.remote.player_asked(&here, &app.playback);
    let (reply, mut done) = oneshot::channel();
    let command = remove(1, queue[1]);
    let request = Request::Order { command, reply };
    send(&mut app, remote(RemoteMsg::Request(2, Slot::new(request)))).await;
    sync(&mut app).await;
    assert_eq!(done.try_recv(), Ok(true));
    assert_eq!(app.playback.queue.len(), queue.len() - 1);
}

#[tokio::test]
async fn a_whole_list_joins_the_queue() {
    let (mut app, _fake, q) = queue_app().await;
    let Answer::Library { playlists, .. } = query(&mut app, Query::Library).await else {
        panic!("the library");
    };
    let source = Source::Playlist(playlists[0].id);
    let Answer::Tracks(tracks) = query(&mut app, Query::Tracks(source.clone())).await else {
        panic!("tracks");
    };
    let added: Vec<Id> = tracks.iter().map(|t| t.id).collect();
    assert!(!added.is_empty());
    let all = |source: &Source, next| Ask::AddAll {
        source: source.clone(),
        next,
    };
    command(&mut app, all(&source, true)).await;
    assert_eq!(ids(&app), [&q[..3], &added, &q[3..]].concat());
    command(&mut app, all(&source, false)).await;
    assert_eq!(ids(&app), [&q[..3], &added, &q[3..], &added].concat());
    let queue = ids(&app);
    for source in [Source::Flow, Source::Album(987_654_321)] {
        assert!(!ordered(&mut app, all(&source, true)).await);
    }
    assert_eq!(ids(&app), queue);
}

#[tokio::test]
async fn what_a_phone_finds_plays() {
    let (mut app, _fake) = remote_app(Settings::default()).await;
    let Answer::Search(empty) = query(&mut app, Query::Search("  ".into())).await else {
        panic!("a search");
    };
    assert_eq!(empty, SearchResults::default());
    let Answer::Search(found) = query(&mut app, Query::Search("lune".into())).await else {
        panic!("a search");
    };
    assert!(!found.tracks.is_empty());
    assert!(found.tracks.iter().all(|t| t.track_token.is_none()));
    assert!(found.artists.iter().all(|a| a.top_tracks.is_empty()));
    // The search page here is not disturbed.
    assert!(app.search.results.is_none());

    let first = found.tracks[0].id;
    command(&mut app, Ask::Start(Source::Track(first))).await;
    assert_eq!(app.playback.queue.len(), 1);
    assert_eq!(app.playback.queue[0].id, first);
    assert!(app.playback.playing);
    let second = found.tracks.last().unwrap().id;
    command(&mut app, Ask::Enqueue(second)).await;
    command(&mut app, Ask::PlayNext(first)).await;
    let queue: Vec<Id> = app.playback.queue.iter().map(|t| t.id).collect();
    assert_eq!(queue, [first, first, second]);

    let artist = found.artists[0].id;
    let Answer::Tracks(top) = query(&mut app, Query::Tracks(Source::Artist(artist))).await else {
        panic!("tracks");
    };
    command(&mut app, Ask::Start(Source::Artist(artist))).await;
    assert_eq!(app.playback.queue.len(), top.len());
    assert_eq!(app.stats.source, "artist");

    command(&mut app, Ask::Start(Source::Flow)).await;
    assert!(app.flow_queue);
    assert_eq!(app.stats.source, "flow");

    let nowhere = Query::Tracks(Source::Album(1));
    assert!(matches!(query(&mut app, nowhere).await, Answer::Failed(_)));
    let nothing = Query::Tracks(Source::Track(1));
    assert!(matches!(query(&mut app, nothing).await, Answer::Failed(_)));
}

#[tokio::test]
async fn the_library_is_given_loaded_or_not_in_the_order_shown() {
    use dz_core::settings::SortKey;
    let (mut app, _fake) = remote_app(Settings::default()).await;
    send(&mut app, Message::Sort(SortList::Albums, SortKey::Title)).await;
    send(
        &mut app,
        Message::Sort(SortList::Favourites, SortKey::Title),
    )
    .await;
    for loaded in [true, false] {
        if !loaded {
            app.library = Library::default();
        }
        let answer = query(&mut app, Query::Library).await;
        let Answer::Library {
            playlists,
            albums,
            artists,
        } = answer
        else {
            panic!("the library");
        };
        assert!(!playlists.is_empty() && !artists.is_empty());
        assert!(playlists.iter().all(|p| p.tracks.is_empty()));
        let shown = app.library.albums.get().unwrap();
        let order = app.shown_items(SortList::Albums, shown);
        let shown: Vec<Id> = order.iter().map(|&i| shown[i].id).collect();
        assert_eq!(albums.iter().map(|a| a.id).collect::<Vec<_>>(), shown);

        if !loaded {
            app.library.favourites = Loadable::Loading;
        }
        let answer = query(&mut app, Query::Tracks(Source::Favourites)).await;
        let Answer::Tracks(favourites) = answer else {
            panic!("tracks");
        };
        command(&mut app, Ask::Start(Source::Favourites)).await;
        let queue: Vec<Id> = app.playback.queue.iter().map(|t| t.id).collect();
        let given: Vec<Id> = favourites.iter().map(|t| t.id).collect();
        assert_eq!(queue, given);
        assert_eq!(app.stats.source, "favourites");

        let playlist = playlists[1].id;
        let Answer::Tracks(tracks) =
            query(&mut app, Query::Tracks(Source::Playlist(playlist))).await
        else {
            panic!("tracks");
        };
        command(&mut app, Ask::Start(Source::Playlist(playlist))).await;
        assert_eq!(app.playback.queue.len(), tracks.len());
    }

    // Started without network: what was downloaded.
    app.account_pending = true;
    app.online = false;
    let answer = query(&mut app, Query::Library).await;
    let Answer::Library { albums, .. } = answer else {
        panic!("the library");
    };
    let downloaded = app.backend.offline_library().await.unwrap();
    assert_eq!(albums.len(), downloaded.albums.len());
    command(&mut app, Ask::Start(Source::Album(albums[0].id))).await;
    assert!(app.playback.playing);
}

#[tokio::test]
async fn a_list_plays_from_the_track_tapped() {
    let (mut app, _fake) = remote_app(Settings::default()).await;
    let Answer::Library { albums, .. } = query(&mut app, Query::Library).await else {
        panic!("the library");
    };
    let playlist = app.library.playlists.get().unwrap()[1].id;
    let artist = app.library.artists.get().unwrap()[0].id;
    for (source, name) in [
        (Source::Album(albums[0].id), "album"),
        (Source::Playlist(playlist), "playlist"),
        (Source::Artist(artist), "artist"),
        (Source::Favourites, "favourites"),
    ] {
        let answer = query(&mut app, Query::Tracks(source.clone())).await;
        let Answer::Tracks(tracks) = answer else {
            panic!("tracks");
        };
        let given: Vec<Id> = tracks.iter().map(|t| t.id).collect();
        let wanted = given[2];
        let first = given.iter().position(|id| *id == wanted);
        for (track, start) in [(wanted, first), (987_654_321, Some(0))] {
            let source = source.clone();
            command(&mut app, Ask::StartAt { source, track }).await;
            let queue: Vec<Id> = app.playback.queue.iter().map(|t| t.id).collect();
            assert_eq!(queue, given, "{name}");
            assert_eq!(app.playback.index, start, "{name}");
            assert_eq!(app.stats.source, name);
            assert!(app.playback.playing);
        }
    }
    let source = Source::Flow;
    command(&mut app, Ask::StartAt { source, track: 1 }).await;
    assert!(app.flow_queue);
}

/// « Aléatoire » on the phone: the shuffle, then the list, before the player said a word.
#[tokio::test]
async fn a_list_starts_with_the_shuffle_just_asked_for() {
    let (mut app, _fake) = remote_app(Settings::default()).await;
    let Answer::Library { albums, .. } = query(&mut app, Query::Library).await else {
        panic!("the library");
    };
    let playlist = app.library.playlists.get().unwrap()[1].id;
    for source in [
        Source::Album(albums[0].id),
        Source::Playlist(playlist),
        Source::Favourites,
    ] {
        for on in [true, false] {
            let request = Request::Command(Ask::SetShuffle(on));
            let shuffling = app.update(remote(RemoteMsg::Request(2, Slot::new(request))));
            assert_ne!(app.playback.shuffle, on, "not told yet");
            command(&mut app, Ask::Start(source.clone())).await;
            settle(&mut app, shuffling).await;
            assert_eq!(app.playback.shuffle, on, "{source:?}");
            assert!(app.playback.playing);
        }
    }
    // Flow has an order of its own.
    command(&mut app, Ask::SetShuffle(true)).await;
    command(&mut app, Ask::Start(Source::Flow)).await;
    assert!(app.flow_queue && !app.playback.shuffle);
}

/// Typing a port while another one than the default is set: the field keeps the focus, whatever
/// button shows beside it.
#[tokio::test]
async fn a_port_is_typed_to_the_end() {
    use iced::advanced::{clipboard, renderer::Headless, widget::operation::focusable::focus};
    use iced::keyboard::key::Named;
    use iced_test::runtime::user_interface::{Cache, UserInterface};
    use iced_test::simulator::{tap_key, typewrite};

    let (mut app, _fake) = remote_app(Settings::default()).await;
    send(&mut app, Message::Settings(SettingsMsg::RemotePort(47_811))).await;
    send(&mut app, remote(RemoteMsg::Settings)).await;
    send(&mut app, remote(RemoteMsg::PortInput(String::new()))).await;

    let window = app.main_window.unwrap();
    let size = main_window_settings().size;
    let mut renderer = <iced::Renderer as Headless>::new(theme::FONT, 16.0.into(), None)
        .await
        .expect("a renderer");
    let mut cache = Cache::default();
    let mut ui = UserInterface::build(app.view(window), size, cache, &mut renderer);
    ui.operate(&renderer, &mut focus::<()>(PORT_INPUT.into()));
    cache = ui.into_cache();
    let keys = typewrite("47822").chain(tap_key(Named::Enter, None));
    for key in keys.collect::<Vec<_>>() {
        let mut messages = Vec::new();
        let mut ui = UserInterface::build(app.view(window), size, cache, &mut renderer);
        let mut clipboard = clipboard::Null;
        let cursor = iced::mouse::Cursor::Unavailable;
        let _ = ui.update(&[key], cursor, &mut renderer, &mut clipboard, &mut messages);
        cache = ui.into_cache();
        for message in messages {
            send(&mut app, message).await;
        }
    }
    assert_eq!(app.settings.remote.port, 47_822);
}

#[tokio::test]
async fn an_invitation_is_renewed_and_cancelled_with_its_dialog() {
    use keyboard::{key::Named, Key, Modifiers};
    let (mut app, fake) = remote_app(Settings::default()).await;
    assert!(app.remote.invite.is_none());
    let url = |app: &App| {
        let invite = app.remote.invite.as_ref().expect("the dialog");
        invite.invitation.as_ref().ok().map(|i| i.url.clone())
    };
    let tick = |secs| remote(RemoteMsg::Tick(Instant::now() + Duration::from_secs(secs)));

    send(&mut app, remote(RemoteMsg::Open)).await;
    let first = url(&app).unwrap();
    send(&mut app, tick(1)).await;
    assert_eq!(url(&app).as_ref(), Some(&first), "still good");
    send(&mut app, tick(EXPIRES.as_secs() - 1)).await;
    let second = url(&app).unwrap();
    assert_ne!(second, first, "renewed before it expires");

    // Another network: the code leads to the new address.
    fake.told().addresses = vec![address(77, "Wi-Fi"), address(5, "Ethernet")];
    send(&mut app, tick(EXPIRES.as_secs() + 10)).await;
    assert!(url(&app).unwrap().starts_with("http://192.168.1.77:"));
    // The user's own choice stays, renewed too, until it is gone.
    send(
        &mut app,
        remote(RemoteMsg::PickAddress(address(5, "Ethernet"))),
    )
    .await;
    assert!(url(&app).unwrap().starts_with("http://192.168.1.5:"));
    send(&mut app, tick(3 * EXPIRES.as_secs())).await;
    assert!(url(&app).unwrap().starts_with("http://192.168.1.5:"));
    fake.told().addresses.clear();
    send(&mut app, tick(4 * EXPIRES.as_secs())).await;
    assert_eq!(url(&app), None, "no network");
    let _ = app.view(app.main_window.unwrap());
    fake.told().addresses = vec![address(20, "Wi-Fi")];
    send(&mut app, tick(4 * EXPIRES.as_secs() + 1)).await;
    assert!(url(&app).unwrap().starts_with("http://192.168.1.20:"));

    // Whatever closes the dialog takes the invitation back.
    assert_eq!(fake.told().cancelled, 0);
    send(&mut app, Message::CloseDialog).await;
    assert!(app.remote.invite.is_none());
    assert_eq!(fake.told().cancelled, 1);
    send(&mut app, remote(RemoteMsg::Open)).await;
    send(&mut app, key(Key::Named(Named::Escape), Modifiers::empty())).await;
    assert_eq!(fake.told().cancelled, 2);
    send(&mut app, remote(RemoteMsg::Open)).await;
    send(&mut app, remote(RemoteMsg::Settings)).await;
    assert_eq!(fake.told().cancelled, 3);
    assert_eq!(app.settings_section, SettingsSection::Phone);
    assert_eq!(app.history.current(), &Route::Settings);
}

#[tokio::test]
async fn a_paired_phone_ends_the_dialog_and_can_be_removed() {
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    let fake = with_fake(&mut app);
    fake.told().devices = vec![phone("old", "Android · Chrome", false)];
    // The button of the top bar; the remote is off: it offers to turn it on.
    send(&mut app, remote(RemoteMsg::Open)).await;
    assert!(app.remote.invite.is_none());
    let mut ui = simulate(&app);
    ui.click("Turn on the remote").expect("the offer");
    let messages: Vec<_> = ui.into_messages().collect();
    for message in messages {
        send(&mut app, message).await;
    }
    assert!(app.settings.remote.enabled);
    assert!(app.remote.invite.is_some(), "the code comes by itself");

    // The one that was there comes back: not the one awaited.
    let old = phone("old", "Android · Chrome", true);
    ask(&mut app, Request::Devices(vec![old.clone()])).await;
    assert!(app.remote.invite.as_ref().unwrap().paired.is_none());
    assert!(app.remote.connected());
    let new = phone("new", "iPhone", true);
    ask(&mut app, Request::Devices(vec![old, new.clone()])).await;
    simulate(&app).find("iPhone is paired").expect("a success");
    // Counted from the pairing, however slow this computer is.
    let (_, since) = app.remote.invite.as_ref().unwrap().paired.clone().unwrap();
    let tick = |secs| remote(RemoteMsg::Tick(since + Duration::from_secs(secs)));
    send(&mut app, tick(1)).await;
    assert!(app.dialog.is_some());
    send(&mut app, tick(4)).await;
    assert!(app.dialog.is_none() && app.remote.invite.is_none());

    send(&mut app, remote(RemoteMsg::Settings)).await;
    fake.told().devices = vec![new.clone()];
    ask(&mut app, Request::Devices(vec![new])).await;
    let mut ui = simulate(&app);
    ui.find("iPhone").expect("the paired phones");
    ui.click("Remove").expect("its button");
    let messages: Vec<_> = ui.into_messages().collect();
    for message in messages {
        send(&mut app, message).await;
    }
    assert!(app.remote.devices.is_empty() && fake.told().devices.is_empty());
}

#[tokio::test]
async fn the_palette_and_the_top_bar_lead_to_the_phone() {
    let settings = Settings {
        language: Language::French,
        ..Settings::default()
    };
    let mut app = logged_in(settings).await;
    open_palette(&mut app).await;
    type_in_palette(&mut app, "telephone").await;
    let index = palette_index(&app, |e| e.command == Command::Act(Act::Phone));
    send(&mut app, palette(PaletteMsg::Click(index))).await;
    assert!(matches!(app.dialog, Some(Dialog::Phone)));
    send(&mut app, Message::CloseDialog).await;
    // The palette has faded out.
    let later = Instant::now() + Duration::from_secs(1);
    send(&mut app, Message::Tick(later)).await;
    let mut ui = simulate(&app);
    let phone = char::from(crate::ui::widgets::icons::Icon::Smartphone);
    ui.click(phone.to_string().as_str()).expect("the button");
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(messages
        .iter()
        .any(|m| matches!(m, Message::Remote(RemoteMsg::Open))));
}

/// What a phone's camera reads in a picture of the window.
fn scanned(png: &std::path::Path) -> String {
    let image = image::open(png).expect("the PNG").to_luma8();
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut seen = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
        image.get_pixel(x as u32, y as u32).0[0]
    });
    let codes = seen.detect_grids();
    assert_eq!(codes.len(), 1, "one code in {}", png.display());
    codes[0].decode().expect("it decodes").1
}

/// Pictures of the window, kept in the folder DEEZRUST_SNAPSHOTS if there is one.
struct Pictures {
    dir: PathBuf,
    kept: bool,
    _temporary: tempfile::TempDir,
}

impl Pictures {
    fn new() -> Self {
        let kept = std::env::var_os("DEEZRUST_SNAPSHOTS").map(PathBuf::from);
        let temporary = tempfile::tempdir().unwrap();
        Self {
            kept: kept.is_some(),
            dir: kept.unwrap_or_else(|| temporary.path().into()),
            _temporary: temporary,
        }
    }

    fn take(&self, app: &App, name: &str, size: Size) -> PathBuf {
        let window = app.main_window.unwrap();
        let mut ui = Simulator::with_size(theme::settings(), size, app.view(window));
        let snapshot = ui.snapshot(&app.theme(window)).expect("the view draws");
        // An older picture would be compared with this one, not replaced.
        let files = || files_of(&self.dir);
        let named = |p: &PathBuf| {
            let file = p.file_name().unwrap_or_default().to_string_lossy();
            file.starts_with(&format!("{name}-")) && file.ends_with(".png")
        };
        for old in files().filter(named) {
            std::fs::remove_file(old).unwrap();
        }
        let path = self.dir.join(name);
        snapshot.matches_image(path).expect("the PNG");
        files().find(named).expect("the PNG is there")
    }
}

fn files_of(dir: &std::path::Path) -> impl Iterator<Item = PathBuf> {
    let files = std::fs::read_dir(dir).unwrap();
    files.flatten().map(|e| e.path())
}

/// The dialog and the settings; the code is read back from the pictures.
/// `DEEZRUST_SNAPSHOTS=<dir> cargo test -p deezrust the_phone_screens` keeps them.
#[tokio::test]
async fn the_phone_screens_draw_and_the_code_scans() {
    let pictures = Pictures::new();
    let write = |app: &App, name: &str, size| pictures.take(app, name, size);
    let full = main_window_settings().size;
    let small = main_window_settings().min_size.unwrap();
    let looks = [
        ("phone-dark-fr", ThemePreset::Dark, Language::French, full),
        (
            "phone-light-en",
            ThemePreset::Light,
            Language::English,
            full,
        ),
        (
            "phone-small-fr",
            ThemePreset::Rouille,
            Language::French,
            small,
        ),
    ];
    for (look, theme, language, size) in looks {
        let mut settings = Settings {
            language,
            ..Settings::default()
        };
        settings.appearance.theme = theme;
        let mut app = logged_in(settings).await;
        let fake = with_fake(&mut app);
        send(&mut app, remote(RemoteMsg::Open)).await;
        if pictures.kept {
            write(&app, &format!("{look}-offer"), size);
        }
        if size == small {
            let more = [address(20, "Wi-Fi"), address(5, "Ethernet")];
            fake.told().addresses = more.into();
        }
        send(&mut app, turn(true)).await;
        let png = write(&app, &format!("{look}-code"), size);
        let invite = app.remote.invite.as_ref().unwrap();
        let shown = &invite.invitation.as_ref().ok().unwrap().url;
        assert_eq!(&scanned(&png), shown);
        if !pictures.kept {
            continue;
        }

        let phones = vec![
            phone("a", "iPhone · Safari", true),
            phone("b", "Android · Chrome", false),
        ];
        ask(&mut app, Request::Devices(phones)).await;
        write(&app, &format!("{look}-paired"), size);
        send(&mut app, remote(RemoteMsg::Settings)).await;
        let tall = Size::new(size.width, 1_300.0);
        write(&app, &format!("{look}-settings"), tall);
        fake.told().refuse = Some(StartError::PortTaken(47_801));
        send(&mut app, Message::Settings(SettingsMsg::RemotePort(47_801))).await;
        send(&mut app, remote(RemoteMsg::PortInput("80".into()))).await;
        send(&mut app, remote(RemoteMsg::SubmitPort)).await;
        write(&app, &format!("{look}-problem"), tall);
    }
}
