//! The party: what guests ask reaches the player as it should, and the dialog never shows the
//! code of the owner in place of theirs.
use super::*;
use crate::app::remote::party::View;
use dz_remote::{Added, Guest, GuestRequest, Party, Refused};

fn guests(names: &[&str]) -> Vec<Guest> {
    let guest = |name: &&str| Guest {
        id: format!("id-{name}"),
        name: (*name).into(),
        connected: true,
    };
    names.iter().map(guest).collect()
}

async fn party_of(app: &mut App, number: u64, names: &[&str]) {
    let guests = guests(names);
    let party = Party { number, guests };
    let request = Request::Party(Some(party));
    let _ = app.update(remote(RemoteMsg::Request(2, Slot::new(request))));
    hear(app).await;
}

/// Hears the player until it has nothing new to say, without waiting for one that is silent.
async fn hear(app: &mut App) {
    for _ in 0..40 {
        let mut events = app.backend.events();
        while let Some(event) = events.next().await {
            let last = matches!(event, BackendEvent::Downloads(_));
            let _ = app.update(Message::Backend(event));
            if last {
                break;
            }
        }
    }
}

fn guest_asks(app: &mut App, request: GuestRequest) {
    let request = Request::Guest(request);
    let _ = app.update(remote(RemoteMsg::Request(2, Slot::new(request))));
}

fn wish(app: &mut App, name: &str, track: Id) -> oneshot::Receiver<Added> {
    let (reply, added) = oneshot::channel();
    let guest = format!("id-{name}");
    let request = GuestRequest::Add {
        guest,
        track,
        reply,
    };
    guest_asks(app, request);
    added
}

async fn add(app: &mut App, name: &str, track: Id) -> Option<Added> {
    let mut added = wish(app, name, track);
    hear(app).await;
    added.try_recv().ok()
}

async fn take_back(app: &mut App, name: &str, track: Id) -> bool {
    let (reply, mut done) = oneshot::channel();
    let guest = format!("id-{name}");
    let request = GuestRequest::TakeBack {
        guest,
        track,
        reply,
    };
    guest_asks(app, request);
    hear(app).await;
    done.try_recv().expect("an answer")
}

async fn search(app: &mut App, text: &str) -> Option<Vec<Track>> {
    let (reply, found) = oneshot::channel();
    let text = text.into();
    let request = Request::Guest(GuestRequest::Search { text, reply });
    send(app, remote(RemoteMsg::Request(2, Slot::new(request)))).await;
    found.await.ok().flatten()
}

/// [`queue_app`] with a party of three, and tracks they found that are not in the queue.
async fn party_app() -> (App, Fake, Vec<Id>, Vec<Id>) {
    let (mut app, fake, queue) = queue_app().await;
    party_of(&mut app, 1, &["Léa", "Tom", "Zoé"]).await;
    let mut found = Vec::new();
    for text in ["a", "e", "o", "i", "u"] {
        let tracks = search(&mut app, text).await.expect("tracks");
        found.extend(tracks.iter().map(|t| t.id));
    }
    let mut seen: HashSet<Id> = queue.iter().copied().collect();
    found.retain(|id| seen.insert(*id));
    assert!(found.len() >= 7, "{} tracks", found.len());
    (app, fake, queue, found)
}

#[tokio::test]
async fn guests_take_turns_after_the_track_playing() {
    let (mut app, fake, q, f) = party_app().await;
    let before = fake.told().published.len();
    // All at once: Léa's three, then Tom's.
    let wishes = [("Léa", 0), ("Léa", 1), ("Léa", 2), ("Tom", 3)];
    let answers = wishes.map(|(name, i)| wish(&mut app, name, f[i]));
    hear(&mut app).await;
    for mut answer in answers {
        assert_eq!(answer.try_recv(), Ok(Added::Yes));
    }
    let now = [&q[..3], &[f[0], f[3], f[1], f[2]], &q[3..]].concat();
    assert_eq!(ids(&app), now);
    assert_eq!(app.playback.index, Some(2), "the music goes on");
    let state = fake.last();
    let told: Vec<Id> = state.queue.iter().map(|t| t.id).collect();
    assert_eq!(told, now);
    let who: Vec<_> = state.asked.iter().map(|(i, g)| (*i, g.as_str())).collect();
    let expected = [(3, "id-Léa"), (4, "id-Tom"), (5, "id-Léa"), (6, "id-Léa")];
    assert_eq!(who, expected);
    // No phone saw a track where it only passed.
    let published = fake.told().published.split_off(before);
    for state in &published {
        assert_eq!(state.queue.last().unwrap().id, q[7]);
    }

    assert_eq!(
        add(&mut app, "Zoé", f[1]).await,
        Some(Added::Refused(Refused::Waiting))
    );
    let playing = app.playback.track.clone().unwrap();
    search(&mut app, &playing.title).await;
    assert_eq!(
        add(&mut app, "Zoé", playing.id).await,
        Some(Added::Refused(Refused::Playing))
    );
    for i in [4, 5] {
        assert_eq!(add(&mut app, "Léa", f[i]).await, Some(Added::Yes));
    }
    assert_eq!(
        add(&mut app, "Léa", f[6]).await,
        Some(Added::Refused(Refused::Full))
    );

    // Their own only.
    assert!(!take_back(&mut app, "Tom", f[0]).await);
    assert!(take_back(&mut app, "Léa", f[0]).await);
    assert!(!take_back(&mut app, "Léa", f[0]).await);
    assert!(!ids(&app).contains(&f[0]));
    assert!(!take_back(&mut app, "Léa", q[4]).await, "the owner's");
    assert_eq!(add(&mut app, "Léa", f[6]).await, Some(Added::Yes));
}

#[tokio::test]
async fn a_guest_adds_only_what_a_guest_found() {
    let (mut app, fake, queue, found) = party_app().await;
    // Of the owner's library, or nothing at all: the same answer.
    let loved = app.backend.favourite_tracks().await.unwrap();
    let loved = loved
        .iter()
        .find(|t| !queue.contains(&t.id) && !found.contains(&t.id));
    for track in loved.map(|t| t.id).into_iter().chain([987_654_321]) {
        assert_eq!(add(&mut app, "Léa", track).await, Some(Added::Failed));
    }
    // Nor somebody who is not there.
    assert_eq!(add(&mut app, "Max", found[0]).await, Some(Added::Failed));
    assert_eq!(ids(&app), queue);
    // Nothing of the session goes along.
    let tracks = search(&mut app, "a").await.unwrap();
    assert!(tracks.iter().all(|t| t.track_token.is_none() && t.readable));
    assert_eq!(search(&mut app, "  ").await, None);
    // The owner's phones find what they found before, and no more.
    let request = Ask::Enqueue(found[0]);
    assert!(!ordered(&mut app, request).await, "found by a guest");
    assert!(fake.last().asked.is_empty());

    // Without an account there is nobody to ask.
    send(&mut app, Message::Login(LoginMsg::Logout)).await;
    assert!(app.remote.hosting.party.is_none());
    assert_eq!(fake.told().parties, [false], "the party ends with it");
    assert_eq!(search(&mut app, "a").await, None);
}

#[tokio::test]
async fn a_guest_sent_away_leaves_nothing_behind() {
    let (mut app, fake, q, f) = party_app().await;
    for (name, i) in [("Léa", 0), ("Tom", 1), ("Léa", 2), ("Léa", 3)] {
        assert_eq!(add(&mut app, name, f[i]).await, Some(Added::Yes));
    }
    send(&mut app, remote(RemoteMsg::SendAway("id-Léa".into()))).await;
    assert_eq!(fake.told().sent_away, ["id-Léa"]);
    // The server tells who is left. One of theirs was on its way.
    let mut late = wish(&mut app, "Léa", f[4]);
    party_of(&mut app, 1, &["Tom", "Zoé"]).await;
    assert_eq!(ids(&app), [&q[..3], &[f[1]], &q[3..]].concat());
    assert!(late.try_recv().is_ok());
    assert_eq!(add(&mut app, "Léa", f[5]).await, Some(Added::Failed));
    assert_eq!(*fake.last().asked, [(3, "id-Tom".to_owned())]);
}

#[tokio::test]
async fn the_owner_does_as_before_and_the_guests_keep_their_turn() {
    let (mut app, fake, q, f) = party_app().await;
    for (name, i) in [("Léa", 0), ("Tom", 1)] {
        add(&mut app, name, f[i]).await;
    }
    let theirs = [f[0], f[1]];
    let next = |app: &App| {
        let first = app.playback.index.unwrap() + 1;
        ids(app)[first..first + 2].to_vec()
    };
    for on in [true, false] {
        let _ = app.update(Message::Player(PlayerCommand::SetShuffle(on)));
        hear(&mut app).await;
        assert_eq!(app.playback.shuffle, on);
        assert_eq!(next(&app), theirs, "shuffle: {on}");
        assert_eq!(app.playback.queue.len(), 10);
    }

    // Something else is started: what the guests asked for comes right after.
    let tracks = app.backend.favourite_tracks().await.unwrap();
    let mut tracks: Vec<Track> = tracks.into_iter().filter(|t| q.contains(&t.id)).collect();
    tracks.truncate(4);
    let play = PlayerCommand::Play {
        tracks: tracks.clone(),
        start: 0,
        mix: None,
    };
    let _ = app.update(Message::Player(play));
    hear(&mut app).await;
    assert_eq!(app.playback.track.as_ref().unwrap().id, tracks[0].id);
    assert_eq!(next(&app), theirs);
    assert_eq!(app.playback.queue.len(), tracks.len() + 2);
    let who = [(1, "id-Léa".to_owned()), (2, "id-Tom".to_owned())];
    assert_eq!(*fake.last().asked, who);

    // Moved by hand, a track is where the owner wants it: the next ones do not follow it there.
    let _ = app.update(Message::Player(PlayerCommand::MoveInQueue {
        from: 1,
        to: 4,
    }));
    hear(&mut app).await;
    assert_eq!(add(&mut app, "Zoé", f[2]).await, Some(Added::Yes));
    assert_eq!(ids(&app)[1..3], [f[1], f[2]]);
    // Removed from here, as any other.
    let _ = app.update(Message::Player(PlayerCommand::RemoveFromQueue(1)));
    hear(&mut app).await;
    assert!(!take_back(&mut app, "Tom", f[1]).await);
    // Once it plays, it cannot be taken back.
    let _ = app.update(Message::Player(PlayerCommand::JumpTo(1)));
    hear(&mut app).await;
    assert!(!take_back(&mut app, "Zoé", f[2]).await);
    assert_eq!(fake.last().asked[0], (1, "id-Zoé".to_owned()));
}

#[tokio::test]
async fn the_end_of_the_party_ends_what_was_asked() {
    let (mut app, fake, q, f) = party_app().await;
    add(&mut app, "Léa", f[0]).await;
    let mut late = [
        wish(&mut app, "Tom", f[1]),
        wish(&mut app, "Zoé", f[2]),
        wish(&mut app, "Léa", f[3]),
    ];
    send(&mut app, remote(RemoteMsg::EndParty)).await;
    assert_eq!(fake.told().parties, [false]);
    hear(&mut app).await;
    for answer in &mut late {
        assert!(!matches!(answer.try_recv(), Ok(Added::Yes)));
    }
    assert_eq!(ids(&app)[..4], [q[0], q[1], q[2], f[0]], "it stays");
    assert!(!ids(&app).contains(&f[2]));
    assert!(fake.last().asked.is_empty());
    assert_eq!(add(&mut app, "Léa", f[4]).await, None);

    // The next party knows nothing of this one.
    party_of(&mut app, 2, &["Léa"]).await;
    assert!(fake.last().asked.is_empty());
    assert_eq!(add(&mut app, "Léa", f[4]).await, Some(Added::Failed));
}

#[tokio::test]
async fn a_player_that_does_not_answer_holds_nobody() {
    let (mut app, fake, _q, f) = party_app().await;
    let mut added = wish(&mut app, "Léa", f[0]);
    // The player says nothing in time.
    for turn in 0..200 {
        let _ = app.update(remote(RemoteMsg::GiveUp(turn)));
    }
    assert_eq!(added.try_recv(), Ok(Added::Failed));
    let sent = fake.told().published.len();
    send(&mut app, Message::ToggleMute).await;
    hear(&mut app).await;
    assert!(fake.told().published.len() > sent, "the phones go on");
}

/// A playlist is started with two commands, and this player tells its queue for one alone.
#[tokio::test]
async fn an_answer_that_gets_lost_does_not_lose_the_tracks_of_the_guests() {
    let (mut app, _fake, q, f) = party_app().await;
    for (name, i) in [("Léa", 0), ("Tom", 1)] {
        add(&mut app, name, f[i]).await;
    }
    let tracks = app.backend.favourite_tracks().await.unwrap();
    let mut tracks: Vec<Track> = tracks.into_iter().filter(|t| q.contains(&t.id)).collect();
    tracks.truncate(4);
    let _ = app.update(Message::CollectionLoaded {
        tracks: Ok(tracks.clone()),
        shuffle: false,
        mix: None,
    });
    hear(&mut app).await;
    for turn in 0..40 {
        let _ = app.update(remote(RemoteMsg::GiveUp(turn)));
        hear(&mut app).await;
    }
    assert_eq!(app.playback.queue.len(), tracks.len() + 2);
    assert_eq!(ids(&app)[1..3], [f[0], f[1]]);
    assert!(take_back(&mut app, "Tom", f[1]).await, "still theirs");
}

/// The code on the screen is the one of the guests as long as they may look at it.
#[tokio::test]
async fn the_two_codes_are_never_shown_together() {
    let settings = Settings {
        language: Language::English,
        ..Settings::default()
    };
    let (mut app, fake) = remote_app(settings).await;
    send(&mut app, remote(RemoteMsg::Open)).await;
    assert!(app.remote.invite.is_some());
    let mut ui = simulate(&app);
    ui.click("Party mode").expect("the way to the party");
    let messages: Vec<_> = ui.into_messages().collect();
    for message in messages {
        send(&mut app, message).await;
    }
    assert_eq!(app.remote.hosting.view, View::Party);
    assert!(app.remote.invite.is_none());
    assert_eq!(fake.told().cancelled, 1, "the other code is dead");
    let mut ui = simulate(&app);
    ui.click("Start the party").expect("the button");
    let messages: Vec<_> = ui.into_messages().collect();
    for message in messages {
        send(&mut app, message).await;
    }
    assert_eq!(fake.told().parties, [true]);
    party_of(&mut app, 1, &["Léa"]).await;
    let url = |app: &App| app.remote.hosting.poster.as_ref().unwrap().url.clone();
    let shown = "http://192.168.1.20:47800/soiree#party-code";
    assert_eq!(url(&app).as_deref(), Some(shown));
    simulate(&app).find("Léa").expect("who is there");
    simulate(&app).find("1 guest").expect("how many");

    // Another network.
    fake.told().addresses = vec![address(77, "Wi-Fi"), address(5, "Ethernet")];
    let later = Instant::now() + Duration::from_secs(10);
    send(&mut app, remote(RemoteMsg::Tick(later))).await;
    assert!(url(&app).unwrap().starts_with("http://192.168.1.77:"));
    let picked = address(5, "Ethernet");
    send(&mut app, remote(RemoteMsg::PickAddress(picked))).await;
    let later = later + Duration::from_secs(10);
    send(&mut app, remote(RemoteMsg::Tick(later))).await;
    assert!(url(&app).unwrap().starts_with("http://192.168.1.5:"));

    // Large, then the party ends elsewhere: not the code that gives full control.
    send(&mut app, remote(RemoteMsg::Show(View::Large))).await;
    simulate(&app)
        .find("Scan to add your tracks")
        .expect("large");
    ask(&mut app, Request::Party(None)).await;
    assert!(app.remote.invite.is_none() && app.remote.hosting.poster.is_none());
    simulate(&app).find("Start the party").expect("the offer");

    // During a party, the button of the top bar leads to it, and the other code warns.
    party_of(&mut app, 2, &[]).await;
    send(&mut app, Message::CloseDialog).await;
    assert!(app.remote.hosting.poster.is_none());
    send(&mut app, remote(RemoteMsg::Open)).await;
    assert_eq!(app.remote.hosting.view, View::Party);
    assert!(app.remote.invite.is_none());
    send(&mut app, remote(RemoteMsg::Show(View::Pair))).await;
    assert!(app.remote.invite.is_some() && app.remote.hosting.poster.is_none());
    let warning = "This code gives full control of DeezRust: it is for you, not for your guests.";
    simulate(&app).find(warning).expect("a warning");

    // So does the one of the settings, which says that it pairs a phone.
    send(&mut app, remote(RemoteMsg::Settings)).await;
    assert!(app.remote.invite.is_none());
    let mut ui = simulate(&app);
    ui.click("Show the QR code").expect("the button");
    let messages: Vec<_> = ui.into_messages().collect();
    for message in messages {
        send(&mut app, message).await;
    }
    assert_eq!(app.remote.hosting.view, View::Pair);
    assert!(app.remote.invite.is_some());

    // It ends in two steps.
    send(&mut app, remote(RemoteMsg::Show(View::Party))).await;
    for (button, over) in [("End the party", false), ("End it", true)] {
        let mut ui = simulate(&app);
        ui.click(button).expect("a button");
        let messages: Vec<_> = ui.into_messages().collect();
        for message in messages {
            send(&mut app, message).await;
        }
        assert_eq!(app.remote.hosting.party.is_none(), over);
    }
    assert_eq!(fake.told().parties, [true, false]);
}

/// `DEEZRUST_SNAPSHOTS=<dir> cargo test -p deezrust the_party_screens` keeps the pictures.
#[tokio::test]
async fn the_party_screens_draw_and_the_code_scans() {
    let pictures = Pictures::new();
    let full = main_window_settings().size;
    let small = main_window_settings().min_size.unwrap();
    let (fr, en) = (Language::French, Language::English);
    let looks = [
        ("party-dark-fr", ThemePreset::Dark, fr, full),
        ("party-light-en", ThemePreset::Light, en, full),
        ("party-small-fr", ThemePreset::Rouille, fr, small),
    ];
    for (look, theme, language, size) in looks {
        let mut settings = Settings {
            language,
            ..Settings::default()
        };
        settings.appearance.theme = theme;
        // Each picture takes seconds: without a look at them, the two that differ most will do.
        if !pictures.kept && theme == ThemePreset::Light {
            continue;
        }
        let (mut app, fake) = remote_app(settings).await;
        if size == small {
            let more = [address(20, "Wi-Fi"), address(5, "Ethernet")];
            fake.told().addresses = more.into();
        }
        send(&mut app, remote(RemoteMsg::Show(View::Party))).await;
        if pictures.kept {
            pictures.take(&app, &format!("{look}-offer"), size);
        }
        party_of(&mut app, 1, &["Léa", "Tom", "Zoé", "Karim", "Invité 5"]).await;
        let hosting = &mut app.remote.hosting;
        hosting.party.as_mut().unwrap().guests[2].connected = false;
        let url = app.remote.hosting.poster.as_ref().unwrap().url.clone();
        for (name, view) in [("code", View::Party), ("large", View::Large)] {
            if !pictures.kept && view == View::Large && size != small {
                continue;
            }
            send(&mut app, remote(RemoteMsg::Show(view))).await;
            let png = pictures.take(&app, &format!("{look}-{name}"), size);
            assert_eq!(Some(scanned(&png)), url);
        }
        if !pictures.kept {
            continue;
        }
        send(&mut app, remote(RemoteMsg::Show(View::Party))).await;
        send(&mut app, remote(RemoteMsg::AskEnd(true))).await;
        pictures.take(&app, &format!("{look}-end"), size);
        send(&mut app, remote(RemoteMsg::Show(View::Pair))).await;
        pictures.take(&app, &format!("{look}-pair"), size);
        send(&mut app, remote(RemoteMsg::Settings)).await;
        let tall = Size::new(size.width, 1_300.0);
        pictures.take(&app, &format!("{look}-settings"), tall);
    }
}
