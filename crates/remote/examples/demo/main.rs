//! The remote, with music that does not exist: `cargo run -p dz-remote --example demo`.
//!
//! Scan the code, or open the address in a browser. The player answers what the phone asks. Lines
//! typed here show the other states; `help` lists them. `--port <n>` and `--english` change the
//! defaults; `--idle` starts with nothing playing, `--long` in the middle of 600 tracks, `--no-name` without a
//! name on the network.
mod covers;

use dz_core::{
    Album, AlbumRef, Artist, ArtistRef, Id, Picture, Playlist, SearchResults, Track, UserRef,
};
use dz_remote::*;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};

/// Title, artist, cover, accent, tracks.
type Record = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

const RECORDS: &[Record] = &[
    (
        "Néons",
        "Lune Rouge",
        "sun-F0567A-2A1454-FFC46B",
        "#F0567A",
        &[
            "Minuit passé",
            "Boulevard des néons",
            "Tes yeux en stéréo",
            "Dernier métro",
            "Satellite",
            "On danse encore",
        ],
    ),
    (
        "Paper Lanterns",
        "Nora Vale",
        "paper-F7F4EE-23262F-E4572E",
        "#E4572E",
        &[
            "Paper Lanterns",
            "The Long Way Home (feat. The Velvet Hours)",
            "Low Tide",
            "Letters to Dublin",
            "Harbour Lights",
        ],
    ),
    (
        "Plein Sud",
        "Atlas Kid",
        "tiles-F2A03D-1F6F78-F6E7CB",
        "#F2A03D",
        &[
            "Plein Sud",
            "Vieux-Port",
            "Mistral",
            "14 juillet",
            "La Corniche",
        ],
    ),
    (
        "Heures Bleues",
        "Brume",
        "waves-0B3A6B-0A1026-7CC4F5",
        "#4C9FE0",
        &[
            "Première neige",
            "Heures bleues",
            "Lac",
            "Brouillard",
            "Respire",
        ],
    ),
    (
        "Vantablack",
        "Kaïs",
        "moon-060607-E9E6DF-060607",
        "#C9C2B4",
        &["Rêves lucides", "3h du mat", "Silence radio", "Ombre"],
    ),
    (
        "Coastline 87",
        "Neon Harbor",
        "city-3B1C6B-F25CA8-140B2B",
        "#F25CA8",
        &[
            "Afterglow",
            "Night Drive",
            "Coastline 87",
            "Arcade Heart",
            "Rotterdam, 2 a.m.",
        ],
    ),
    (
        "Maré Alta",
        "Mira Sol",
        "bloom-0E4D43-9BE8C0-FFD166",
        "#35C08A",
        &["Maré alta", "Saudade Club", "Sol de inverno", "Areia"],
    ),
    (
        "Static Bloom",
        "The Velvet Hours",
        "rings-F3E9D8-D7263D-1B1B1E",
        "#D7263D",
        &[
            "Static Bloom",
            "Overdrive Hearts",
            "Telephone Wires",
            "Manchester Rain",
        ],
    ),
    (
        "Lumière d’hiver",
        "Solène Marchetti",
        "strings-E9E3F4-A99BC9-FFFFFF",
        "#A99BC9",
        &[
            "Lumière d’hiver",
            "Valse pour Anna",
            "Nocturne en gris",
            "La dernière page",
        ],
    ),
];

const FACES: &[&str] = &[
    "face-F0567A-F2C9A8-2A1454",
    "face-CBB994-EBC7A6-6B3A1E",
    "face-1F6F78-A66A43-15100E",
    "face-4C7FA8-E8D2BF-22303F",
    "face-3A3A3F-B98560-0B0B0D",
    "face-F25CA8-D9A98C-1B0F33",
    "face-35C08A-9C6240-1D1510",
    "face-D7263D-F0CDB2-5A2B16",
    "face-A99BC9-F1D9C6-3B2A4F",
];

const PLAYLISTS: &[(&str, &str, &str)] = &[
    ("Route de nuit", "Camille", "city-10243E-F6C667-0A0F1C"),
    (
        "Dimanche au ralenti",
        "Camille",
        "waves-D98E73-5B2B3A-FCE7D2",
    ),
    (
        "Coups de cœur 2026",
        "Camille",
        "bloom-7A1E48-FF9EB5-FFE3A3",
    ),
    ("Focus", "DeezRust", "strings-1C5C54-0B2321-B7F0DC"),
    ("Ça réveille", "Camille", "rings-FFC94A-F2542D-31263E"),
    ("Café crème", "Nora", "tiles-C9A27E-5B3A29-F3E6D5"),
];

/// What the fake Deezer holds.
struct Music {
    tracks: Vec<Track>,
    /// The accent of each track, as the app would find it on the cover.
    accents: Vec<&'static str>,
    albums: Vec<Album>,
    artists: Vec<Artist>,
    playlists: Vec<Playlist>,
}

fn picture(key: &str) -> Picture {
    Picture {
        md5: key.into(),
        kind: "cover".into(),
    }
}

fn music() -> Music {
    let (mut tracks, mut accents, mut albums, mut artists) = (vec![], vec![], vec![], vec![]);
    for (n, (title, artist, cover, accent, names)) in (0_u64..).zip(RECORDS) {
        let by = ArtistRef {
            id: 100 + n,
            name: (*artist).into(),
            picture: picture(FACES[n as usize % FACES.len()]),
        };
        let album = AlbumRef {
            id: 200 + n,
            title: (*title).into(),
            cover: picture(cover),
        };
        let own: Vec<_> = (0_u64..)
            .zip(*names)
            .map(|(i, name)| Track {
                id: 1000 + n * 20 + i,
                title: (*name).into(),
                artists: vec![by.clone()],
                album: album.clone(),
                duration_secs: (150 + (n * 47 + i * 31) % 130) as u32,
                explicit: (n + i) % 5 == 4,
                readable: true,
                // To check that they never leave.
                track_token: Some("demo-token".into()),
                isrc: Some("demo-isrc".into()),
                ..Track::default()
            })
            .collect();
        artists.push(Artist {
            id: by.id,
            name: by.name.clone(),
            picture: by.picture.clone(),
            top_tracks: own.clone(),
            ..Artist::default()
        });
        albums.push(Album {
            id: album.id,
            title: album.title.clone(),
            artists: vec![by],
            cover: album.cover.clone(),
            tracks: own.clone(),
            ..Album::default()
        });
        accents.extend(own.iter().map(|_| *accent));
        tracks.extend(own);
    }
    let playlist = |(n, (title, by, cover)): (usize, &(&str, &str, &str))| {
        let skip = n * 5;
        let own: Vec<Track> = tracks
            .iter()
            .cycle()
            .skip(skip)
            .step_by(n + 2)
            .take(14 + n * 3)
            .cloned()
            .collect();
        Playlist {
            id: 300 + n as Id,
            title: (*title).into(),
            creator: Some(UserRef {
                name: (*by).into(),
                ..UserRef::default()
            }),
            picture: picture(cover),
            track_count: own.len() as u32,
            tracks: own,
            ..Playlist::default()
        }
    };
    Music {
        playlists: PLAYLISTS.iter().enumerate().map(playlist).collect(),
        tracks,
        accents,
        albums,
        artists,
    }
}

impl Music {
    fn tracks_of(&self, source: &Source) -> Vec<Track> {
        match source {
            Source::Flow => self
                .tracks
                .iter()
                .cycle()
                .skip(7)
                .step_by(5)
                .take(30)
                .cloned()
                .collect(),
            Source::Favourites => self.tracks.iter().step_by(2).cloned().collect(),
            Source::Track(id) => self
                .tracks
                .iter()
                .filter(|t| t.id == *id)
                .cloned()
                .collect(),
            Source::Album(id) => {
                let album = self.albums.iter().find(|a| a.id == *id);
                album.map(|a| a.tracks.clone()).unwrap_or_default()
            }
            Source::Playlist(id) => {
                let playlist = self.playlists.iter().find(|p| p.id == *id);
                playlist.map(|p| p.tracks.clone()).unwrap_or_default()
            }
            Source::Artist(id) => {
                let artist = self.artists.iter().find(|a| a.id == *id);
                artist.map(|a| a.top_tracks.clone()).unwrap_or_default()
            }
        }
    }

    fn answer(&self, query: Query) -> Answer {
        match query {
            Query::Library => Answer::Library {
                playlists: self.playlists.clone(),
                albums: self.albums.clone(),
                artists: self.artists.clone(),
            },
            Query::Tracks(source) => Answer::Tracks(self.tracks_of(&source)),
            Query::Search(text) => {
                let text = text.to_lowercase();
                let has = |name: &str| name.to_lowercase().contains(&text);
                let tracks = self
                    .tracks
                    .iter()
                    .filter(|t| has(&t.title) || has(&t.artist_names()) || has(&t.album.title));
                let albums = self.albums.iter();
                Answer::Search(SearchResults {
                    tracks: tracks.cloned().collect(),
                    albums: albums
                        .filter(|a| has(&a.title) || has(&a.artists[0].name))
                        .cloned()
                        .collect(),
                    artists: self
                        .artists
                        .iter()
                        .filter(|a| has(&a.name))
                        .cloned()
                        .collect(),
                    playlists: self
                        .playlists
                        .iter()
                        .filter(|p| has(&p.title))
                        .cloned()
                        .collect(),
                    ..SearchResults::default()
                })
            }
        }
    }
}

/// The fake player.
struct Player {
    music: Arc<Music>,
    state: State,
    loved: Vec<Id>,
    /// The party, while there is one: who asked for what.
    turns: Option<Turns>,
    at: Instant,
}

impl Player {
    fn new(music: Arc<Music>, idle: bool) -> Self {
        let loved = music.tracks.iter().step_by(2).map(|t| t.id).collect();
        let mut player = Self {
            music,
            state: State {
                volume: 0.62,
                accent: "#FF4F1F".into(),
                signed_in: true,
                online: true,
                ..State::default()
            },
            loved,
            turns: None,
            at: Instant::now(),
        };
        if !idle {
            player.play_all(Source::Playlist(300), None);
            player.go(2);
            player.state.position_ms = 64_000;
        }
        player
    }

    fn play_all(&mut self, source: Source, from: Option<Id>) {
        let queue = self.music.tracks_of(&source);
        if queue.is_empty() {
            return;
        }
        let index = queue.iter().position(|t| Some(t.id) == from).unwrap_or(0);
        self.state.queue = Arc::new(queue);
        self.go(index);
    }

    /// Plays the entry `index`; past the end, stops.
    fn go(&mut self, index: usize) {
        let Some(track) = self.state.queue.get(index).cloned() else {
            self.state.playing = false;
            self.state.position_ms = 0;
            return;
        };
        let known = self.music.tracks.iter().position(|t| t.id == track.id);
        self.state.accent = known.map_or("#FF4F1F", |i| self.music.accents[i]).into();
        self.state.duration_ms = u64::from(track.duration_secs) * 1000;
        self.state.track = Some(track);
        self.state.index = Some(index);
        self.state.position_ms = 0;
        self.state.playing = true;
    }

    fn next(&mut self) {
        let next = self.state.index.map_or(0, |i| i + 1);
        let around = self.state.repeat == Repeat::All && next >= self.state.queue.len();
        self.go(if around { 0 } else { next });
    }

    fn tick(&mut self) {
        let since = self.at.elapsed().as_millis() as u64;
        self.at = Instant::now();
        if !self.state.playing {
            return;
        }
        self.state.position_ms += since;
        if self.state.position_ms >= self.state.duration_ms {
            match self.state.repeat {
                Repeat::One => self.state.position_ms = 0,
                _ => self.next(),
            }
        }
    }

    /// Finds the tracks of the guests again, after anything that changed the queue.
    fn follow(&mut self) {
        let asked = self.turns.as_mut().map(|turns| {
            let queue = self.state.queue.iter().map(|t| t.id).collect();
            turns.told(queue, self.state.index);
            turns.arrived();
            turns.asked()
        });
        self.state.asked = Arc::new(asked.unwrap_or_default());
    }

    /// The party started, changed or ended.
    fn party(&mut self, party: Option<&Party>) {
        self.follow();
        let Some(party) = party else {
            self.turns = None;
            return;
        };
        let turns = self.turns.get_or_insert_default();
        let mut asked: Vec<_> = turns.list().into_iter().map(|a| a.guest).collect();
        asked.dedup();
        for guest in asked {
            if !party.guests.iter().any(|g| g.id == guest) {
                for index in turns.all_of(&guest) {
                    Arc::make_mut(&mut self.state.queue).remove(index);
                }
                self.follow();
                return self.party(Some(party));
            }
        }
    }

    fn add_for(&mut self, guest: String, track: Id) -> Added {
        self.follow();
        let Some(turns) = &mut self.turns else {
            return Added::Failed;
        };
        if let Err(why) = turns.check(&guest, track) {
            return Added::Refused(why);
        }
        let found = self.music.tracks.iter().find(|t| t.id == track);
        let Some(found) = found.cloned() else {
            return Added::Failed;
        };
        let at = turns.next_place(&guest);
        turns.expect([Asked { guest, track }]);
        Arc::make_mut(&mut self.state.queue).insert(at, found);
        if self.state.index.is_none() {
            self.go(0);
        }
        self.follow();
        Added::Yes
    }

    fn take_back(&mut self, guest: &str, track: Id) -> bool {
        self.follow();
        let index = self.turns.as_ref().and_then(|t| t.take_back(guest, track));
        if let Some(index) = index {
            Arc::make_mut(&mut self.state.queue).remove(index);
        }
        index.is_some()
    }

    fn insert(&mut self, id: Id, next: bool) {
        let found = self.music.tracks.iter().find(|t| t.id == id);
        if let Some(track) = found.cloned() {
            let queue = Arc::make_mut(&mut self.state.queue);
            let end = queue.len();
            let at = if next {
                self.state.index.map_or(0, |i| i + 1)
            } else {
                end
            };
            queue.insert(at.min(end), track);
        }
    }

    /// False when it was refused.
    fn run(&mut self, command: Command) -> bool {
        self.tick();
        let is = |queue: &[Track], index: usize, id| queue.get(index).is_some_and(|t| t.id == id);
        match command {
            Command::Play => self.state.playing = self.state.track.is_some(),
            Command::Pause => self.state.playing = false,
            Command::TogglePause => self.state.playing = !self.state.playing,
            Command::Next => self.next(),
            Command::Previous if self.state.position_ms > 3000 => self.state.position_ms = 0,
            Command::Previous => self.go(self.state.index.unwrap_or(0).saturating_sub(1)),
            Command::Seek(ms) => self.state.position_ms = ms.min(self.state.duration_ms),
            Command::SetVolume(volume) => {
                self.state.volume = volume;
                self.state.muted = false;
            }
            Command::SetMuted(muted) => self.state.muted = muted,
            Command::SetShuffle(on) => self.state.shuffle = on,
            Command::SetRepeat(repeat) => self.state.repeat = repeat,
            Command::SetFavourite(id, on) => {
                self.loved.retain(|l| *l != id);
                if on {
                    self.loved.push(id);
                }
            }
            Command::JumpTo { index, track } if is(&self.state.queue, index, track) => {
                self.go(index)
            }
            Command::RemoveFromQueue { index, track } if is(&self.state.queue, index, track) => {
                Arc::make_mut(&mut self.state.queue).remove(index);
                match self.state.index {
                    Some(at) if index < at => self.state.index = Some(at - 1),
                    Some(at) if index == at => self.go(at),
                    _ => {}
                }
            }
            Command::MoveInQueue { index, track, to }
                if is(&self.state.queue, index, track)
                    && self.state.index != Some(index)
                    && !matches!(to, Place::After { index, track } if !is(&self.state.queue, index, track)) =>
            {
                let playing = self.state.index;
                if let Some(turns) = &mut self.turns {
                    turns.moved(index);
                }
                let queue = Arc::make_mut(&mut self.state.queue);
                let to = to.index(index, playing, queue.len());
                let track = queue.remove(index);
                queue.insert(to, track);
                self.state.index =
                    playing.map(|i| i - usize::from(index < i) + usize::from(to < i));
            }
            Command::ClearUpcoming { playing, total }
                if total == self.state.queue.len()
                    && playing.map(|(i, _)| i) == self.state.index
                    && playing.is_none_or(|(i, id)| is(&self.state.queue, i, id)) =>
            {
                Arc::make_mut(&mut self.state.queue).truncate(playing.map_or(0, |(i, _)| i + 1));
            }
            Command::AddAll { source, next } => {
                let tracks = self.music.tracks_of(&source);
                let queue = Arc::make_mut(&mut self.state.queue);
                let first = self.state.index.map_or(0, |i| i + 1);
                let at = if next { first } else { queue.len() };
                queue.splice(at..at, tracks);
            }
            Command::JumpTo { .. }
            | Command::RemoveFromQueue { .. }
            | Command::MoveInQueue { .. }
            | Command::ClearUpcoming { .. } => return false,
            Command::Start(source) => self.play_all(source, None),
            Command::StartAt { source, track } => self.play_all(source, Some(track)),
            Command::PlayNext(id) => self.insert(id, true),
            Command::Enqueue(id) => self.insert(id, false),
        }
        true
    }

    fn state(&mut self) -> State {
        self.tick();
        let id = self.state.track.as_ref().map(|t| t.id);
        self.state.favourite = id.is_some_and(|id| self.loved.contains(&id));
        self.follow();
        self.state.clone()
    }
}

const HELP: &str = "code      another pairing code
cancel    cancel the code
remove    unpair every phone
party     starts a party and shows the code of its guests, or ends it
skip      the next track
offline   Deezer offline, or back
account   signed out, or back in
idle      nothing playing
french, english
quit";

/// Light on dark, as most terminals are: inverted, the code still reads.
fn draw_code(url: &str) {
    use qrcode::render::unicode::Dense1x2;
    if let Ok(code) = qrcode::QrCode::new(url) {
        let mut image = code.render::<Dense1x2>();
        let image = image
            .dark_color(Dense1x2::Light)
            .light_color(Dense1x2::Dark);
        println!("{}", image.build());
    }
}

/// The address with ours in its place: what is on this computer finds it whatever the network.
fn local(url: &str) -> String {
    let (_, rest) = url.rsplit_once(':').unwrap_or_default();
    format!("http://127.0.0.1:{rest}")
}

fn show_party(server: &Server, qr: bool) {
    let address = server.addresses().into_iter().next();
    let Some(url) = address.and_then(|a| server.party_url(&a)) else {
        return println!("No code for the guests: no network.");
    };
    if qr {
        draw_code(&url);
    }
    println!("Guests:        {url}");
    println!("Guests here:   {}", local(&url));
}

fn show_code(server: &Server, qr: bool) -> Option<Instant> {
    let pairing = match server.invite(None) {
        Ok(pairing) => pairing,
        Err(error) => {
            println!("No code: {error}");
            return None;
        }
    };
    if qr {
        draw_code(&pairing.url);
    }
    println!("Phone:         {}", pairing.url);
    println!("This computer: {}", local(&pairing.url));
    Some(pairing.expires_at)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    draw_pictures(covers::draw);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let port = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1)?.parse().ok());
    let config = Config {
        port: port.unwrap_or(DEFAULT_PORT),
        devices_file: std::env::temp_dir().join("deezrust-remote-demo.json"),
        computer: "PC du salon".into(),
        language: if has("--english") {
            Language::English
        } else {
            Language::French
        },
    };
    let (mut server, mut requests) = Server::start(config).await?;
    if !has("--no-name") {
        server.answer_to_name();
    }
    for address in server.addresses() {
        println!("Address: {} ({})", address.ip, address.interface);
    }
    let qr = !has("--no-qr");
    let mut expires_at = show_code(&server, qr);
    println!("Type `help` for the other states.");

    let music = Arc::new(music());
    let mut player = Player::new(music.clone(), has("--idle"));
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut typing = true;
    if has("--long") {
        let long = music.tracks.iter().cycle().take(600).cloned().collect();
        player.state.queue = Arc::new(long);
        player.go(120);
    }
    let mut known = server.devices().len();
    let mut party = None;
    loop {
        let mut answer = None;
        let mut added = None;
        tokio::select! {
            _ = tick.tick() => {}
            line = lines.next_line(), if typing => match line.ok().flatten().as_deref().map(str::trim) {
                None => typing = false,
                Some("quit") => return Ok(()),
                Some("code") => expires_at = show_code(&server, qr),
                Some("cancel") => { server.cancel_invitation(); expires_at = None; }
                Some("remove") => server.devices().iter().for_each(|d| server.remove(&d.id)),
                Some("party") if server.party().is_some() => server.end_party(),
                Some("party") => { server.start_party(); }
                Some("skip") => player.next(),
                Some("offline") => player.state.online = !player.state.online,
                Some("account") => player.state.signed_in = !player.state.signed_in,
                Some("idle") => {
                    let state = State { track: None, playing: false, index: None, queue: Arc::default(), ..player.state.clone() };
                    player.state = State { accent: "#FF4F1F".into(), ..state };
                }
                Some("french") => server.set_language(Language::French),
                Some("english") => server.set_language(Language::English),
                Some(_) => println!("{HELP}"),
            },
            request = requests.recv() => match request {
                None => return Ok(()),
                Some(Request::Command(command)) => {
                    println!("{command:?}");
                    player.run(command);
                }
                Some(Request::Order { command, reply }) => {
                    println!("{command:?}");
                    answer = Some((reply, player.run(command)));
                }
                Some(Request::Query { query, reply }) => {
                    println!("{query:?}");
                    let music = music.clone();
                    tokio::spawn(async move {
                        // About what Deezer takes.
                        tokio::time::sleep(Duration::from_millis(350)).await;
                        let _ = reply.send(music.answer(query));
                    });
                }
                Some(Request::Guest(GuestRequest::Search { text, reply })) => {
                    println!("A guest searches {text:?}");
                    let music = music.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(350)).await;
                        let found = match music.answer(Query::Search(text)) {
                            Answer::Search(found) => Some(found.tracks),
                            _ => None,
                        };
                        let _ = reply.send(found);
                    });
                }
                Some(Request::Guest(GuestRequest::Add { guest, track, reply })) => {
                    added = Some((reply, player.add_for(guest, track)));
                }
                Some(Request::Guest(GuestRequest::TakeBack { guest, track, reply })) => {
                    answer = Some((reply, player.take_back(&guest, track)));
                }
                Some(Request::Party(now)) => {
                    let names = now.iter().flat_map(|p| &p.guests).map(|g| g.name.as_str());
                    println!("Party: {}", if now.is_some() { names.collect::<Vec<_>>().join(", ") } else { "over".into() });
                    player.party(now.as_ref());
                    let number = now.map(|p| p.number);
                    if number.is_some() && number != party {
                        show_party(&server, qr);
                    }
                    party = number;
                }
                Some(Request::Devices(devices)) => {
                    let names = devices.iter().map(|d| format!("{}{}", d.name, if d.connected { " (connected)" } else { "" }));
                    println!("Phones: [{}]", names.collect::<Vec<_>>().join(", "));
                    if devices.len() > known {
                        expires_at = show_code(&server, false);
                    }
                    known = devices.len();
                }
            },
        }
        if expires_at.is_some_and(|at| at <= Instant::now()) {
            expires_at = show_code(&server, false);
        }
        server.publish(player.state());
        // After what it changed.
        if let Some((reply, done)) = answer {
            println!("{}", if done { "done" } else { "refused" });
            let _ = reply.send(done);
        }
        if let Some((reply, added)) = added {
            println!("{added:?}");
            let _ = reply.send(added);
        }
    }
}
