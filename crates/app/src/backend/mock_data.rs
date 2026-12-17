//! A deterministic, fictional catalogue for the mock backend.
use dz_core::{
    Album, AlbumRef, Artist, ArtistRef, AudioQuality, Episode, Id, Item, LyricLine, Lyrics, Mix,
    Picture, Playlist, Podcast, Section, Track, User, UserRef,
};

/// Small deterministic generator (xorshift), so the fake data never changes between runs.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    pub fn range(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high - low).max(1)
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.next() as usize % items.len()]
    }
}

pub fn picture(kind: &str, id: u64) -> Picture {
    Picture {
        md5: format!("mock{:016x}", id.wrapping_mul(0x2545_F491_4F6C_DD1D)),
        kind: kind.into(),
    }
}

struct ArtistDef {
    name: &'static str,
    fans: u64,
    bio: &'static str,
    albums: &'static [(&'static str, &'static str, &'static str)],
}

/// A fixed "now" for the dates of the mock library (December 2025), and a day, in seconds.
const MOCK_NOW: u64 = 1_765_000_000;
const DAY: u64 = 86_400;

const ARTISTS: &[ArtistDef] = &[
    ArtistDef {
        name: "Lune Rouge",
        fans: 1_284_000,
        bio: "Duo électro-pop lyonnais, entre synthés analogiques et refrains en français.",
        albums: &[
            ("Néons", "2026-03-14", "album"),
            ("Minuit Express", "2024-10-04", "album"),
            ("Satellite", "2025-06-20", "single"),
        ],
    },
    ArtistDef {
        name: "Nora Vale",
        fans: 842_500,
        bio: "Songwriter from Dublin writing quiet, cinematic folk.",
        albums: &[
            ("Paper Lanterns", "2025-11-07", "album"),
            ("Low Tide", "2023-04-21", "ep"),
        ],
    },
    ArtistDef {
        name: "Atlas Kid",
        fans: 2_031_000,
        bio: "Rappeur marseillais, plume précise et productions lumineuses.",
        albums: &[
            ("Plein Sud", "2026-01-30", "album"),
            ("Vieux Port", "2024-05-17", "album"),
        ],
    },
    ArtistDef {
        name: "The Velvet Hours",
        fans: 615_300,
        bio: "Five-piece indie rock band from Manchester.",
        albums: &[
            ("Static Bloom", "2025-09-12", "album"),
            ("Overdrive Hearts", "2022-02-25", "album"),
        ],
    },
    ArtistDef {
        name: "Mira Sol",
        fans: 1_502_900,
        bio: "Chanteuse franco-brésilienne : soul, bossa et grooves solaires.",
        albums: &[
            ("Maré Alta", "2025-07-04", "album"),
            ("Saudade Club", "2026-05-22", "ep"),
        ],
    },
    ArtistDef {
        name: "Brume",
        fans: 238_700,
        bio: "Producteur ambient. Nappes, field recordings et piano feutré.",
        albums: &[("Heures Bleues", "2024-12-06", "album")],
    },
    ArtistDef {
        name: "Neon Harbor",
        fans: 973_100,
        bio: "Synthwave from Rotterdam, made for night drives.",
        albums: &[
            ("Afterglow", "2025-02-14", "album"),
            ("Coastline 87", "2023-08-11", "album"),
        ],
    },
    ArtistDef {
        name: "Solène Marchetti",
        fans: 401_800,
        bio: "Pianiste et compositrice, entre néo-classique et musique de film.",
        albums: &[("Lumière d'hiver", "2026-02-13", "album")],
    },
    ArtistDef {
        name: "Kaïs",
        fans: 1_120_400,
        bio: "R&B nocturne et voix voilée, révélé sur les réseaux en 2024.",
        albums: &[
            ("Rêves lucides", "2025-10-17", "album"),
            ("3h du mat", "2026-06-05", "single"),
        ],
    },
    ArtistDef {
        name: "Pacific Drive",
        fans: 356_200,
        bio: "Surf-rock instrumental band from San Diego.",
        albums: &[("Saltwater Radio", "2024-07-19", "album")],
    },
];

const WORDS_A: &[&str] = &[
    "Midnight",
    "Velours",
    "Golden",
    "Électrique",
    "Paper",
    "Silver",
    "Nuit",
    "Blue",
    "Soleil",
    "Echo",
    "Crystal",
    "Lointain",
    "Wild",
    "Dernier",
    "Slow",
    "Hollow",
    "Infini",
    "Neon",
];
const WORDS_B: &[&str] = &[
    "Avenue", "Horizon", "Waves", "Mirage", "Hearts", "Lumière", "Signal", "Rivière", "Dreams",
    "Cascade", "Skyline", "Saison", "Fever", "Comète", "Garden", "Vertige", "Motel", "Tempête",
];

const LABELS: &[&str] = &[
    "Nébuleuse Records",
    "Harbor Sound",
    "Maison Lumen",
    "Indigo Music",
];

const LYRICS: &[&str] = &[
    "On roule sans phare dans la ville endormie",
    "Les néons nous racontent ce qu'on n'a pas dit",
    "Your voice is a lighthouse over the sea",
    "And every wave keeps pulling me back to you",
    "",
    "Encore une heure avant que le jour se lève",
    "Encore un mot avant que tout s'achève",
    "We were young and the night was ours",
    "Counting cars instead of counting stars",
    "",
    "Reste encore, reste encore",
    "Le silence a le goût de l'or",
    "Hold on, hold on",
    "Till the radio plays our song",
    "",
    "Et si demain n'existait pas",
    "On danserait juste ici, toi et moi",
    "Under the lights, under the lights",
    "Everything feels right tonight",
];

/// The whole fake catalogue.
pub struct Catalog {
    pub user: User,
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub playlists: Vec<Playlist>,
    pub podcasts: Vec<Podcast>,
    pub mixes: Vec<Mix>,
    pub devices: Vec<String>,
}

impl Catalog {
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.albums.iter().flat_map(|a| a.tracks.iter())
    }

    pub fn track(&self, id: Id) -> Option<&Track> {
        self.tracks().find(|t| t.id == id)
    }

    /// `count` tracks picked deterministically from the whole catalogue.
    pub fn sample(&self, seed: u64, count: usize) -> Vec<Track> {
        let all: Vec<&Track> = self.tracks().collect();
        let mut rng = Rng::new(seed);
        let mut out: Vec<Track> = Vec::with_capacity(count);
        while out.len() < count.min(all.len()) {
            let track = *rng.pick(&all);
            if !out.iter().any(|t| t.id == track.id) {
                out.push(track.clone());
            }
        }
        out
    }

    pub fn lyrics(&self, track_id: Id) -> Option<Lyrics> {
        let track = self.track(track_id)?;
        if !track.has_lyrics {
            return None;
        }
        let mut rng = Rng::new(track_id);
        let offset = rng.range(0, LYRICS.len() as u64) as usize;
        let mut start_ms = 6_000;
        let mut synced = Vec::new();
        while start_ms + 4_000 < u64::from(track.duration_secs) * 1000 {
            let text = LYRICS[(offset + synced.len()) % LYRICS.len()];
            let duration_ms = if text.is_empty() { 2_500 } else { 4_200 };
            synced.push(LyricLine {
                start_ms,
                duration_ms,
                text: text.into(),
            });
            start_ms += duration_ms;
        }
        let plain = synced
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Some(Lyrics {
            synced,
            plain: Some(plain),
            copyright: Some(format!("© {} — paroles fictives", track.artist_names())),
        })
    }

    /// Home or Explore sections, titled in English or French.
    pub fn sections(&self, explore: bool, english: bool) -> Vec<Section> {
        let title = |fr: &str, en: &str| {
            if english {
                en.to_owned()
            } else {
                fr.to_owned()
            }
        };
        let albums = |skip: usize, n: usize| -> Vec<Item> {
            self.albums
                .iter()
                .skip(skip)
                .take(n)
                .cloned()
                .map(Item::Album)
                .collect()
        };
        let playlists = |skip: usize, n: usize| -> Vec<Item> {
            self.playlists
                .iter()
                .skip(skip)
                .take(n)
                .cloned()
                .map(Item::Playlist)
                .collect()
        };
        if explore {
            let genres = [("rock", "Rock"), ("jazz", "Jazz"), ("electro", "Electro")];
            return vec![
                Section {
                    title: title("Genres", "Genres"),
                    subtitle: None,
                    items: (0..)
                        .zip(genres)
                        .map(|(n, (id, name))| {
                            Item::Mix(Mix {
                                id: format!("page:channels/{id}"),
                                title: name.to_owned(),
                                subtitle: None,
                                picture: picture("misc", 900 + n),
                            })
                        })
                        .collect(),
                },
                Section {
                    title: title("Nouveautés", "New releases"),
                    subtitle: Some(title("Les sorties de la semaine", "Out this week")),
                    items: albums(3, 10),
                },
                Section {
                    title: title("Playlists du moment", "Trending playlists"),
                    subtitle: None,
                    items: playlists(0, 10),
                },
                Section {
                    title: title("Artistes populaires", "Popular artists"),
                    subtitle: None,
                    items: self.artists.iter().cloned().map(Item::Artist).collect(),
                },
                Section {
                    title: title("Podcasts à découvrir", "Podcasts to discover"),
                    subtitle: None,
                    items: self.podcasts.iter().cloned().map(Item::Podcast).collect(),
                },
            ];
        }
        vec![
            Section {
                title: title("Vos mixes", "Your mixes"),
                subtitle: Some(title(
                    "Flow et mixes taillés pour vous",
                    "Flow and mixes made for you",
                )),
                items: self.mixes.iter().cloned().map(Item::Mix).collect(),
            },
            Section {
                title: title("Écoutés récemment", "Recently played"),
                subtitle: None,
                items: albums(0, 4).into_iter().chain(playlists(2, 4)).collect(),
            },
            Section {
                title: title("Faits pour vous", "Made for you"),
                subtitle: None,
                items: playlists(0, 8),
            },
            Section {
                title: title("Nouveautés de vos artistes", "New from your artists"),
                subtitle: None,
                items: albums(6, 8),
            },
            Section {
                title: title("Artistes à suivre", "Artists to follow"),
                subtitle: None,
                items: self
                    .artists
                    .iter()
                    .rev()
                    .cloned()
                    .map(Item::Artist)
                    .collect(),
            },
            Section {
                title: title("Podcasts populaires", "Popular podcasts"),
                subtitle: None,
                items: self.podcasts.iter().cloned().map(Item::Podcast).collect(),
            },
        ]
    }
}

pub fn artist_ref(artist: &Artist) -> ArtistRef {
    ArtistRef {
        id: artist.id,
        name: artist.name.clone(),
        picture: artist.picture.clone(),
    }
}

pub fn build() -> Catalog {
    let mut rng = Rng::new(42);
    let mut artists = Vec::new();
    let mut albums = Vec::new();
    let mut track_id: Id = 100_000;

    for (a_index, def) in ARTISTS.iter().enumerate() {
        let artist_id = 1_000 + a_index as Id;
        let mut artist = Artist {
            id: artist_id,
            name: def.name.into(),
            picture: picture("artist", artist_id),
            fans: Some(def.fans),
            bio: Some(def.bio.into()),
            ..Artist::default()
        };
        let aref = artist_ref(&artist);
        for (b_index, (title, date, kind)) in def.albums.iter().enumerate() {
            let album_id = 2_000 + (a_index * 10 + b_index) as Id;
            let cover = picture("cover", album_id);
            let count = match *kind {
                "single" => 2,
                "ep" => 5,
                _ => rng.range(9, 14) as u32,
            };
            let album_ref = AlbumRef {
                id: album_id,
                title: (*title).into(),
                cover: cover.clone(),
            };
            let tracks = (0..count)
                .map(|n| {
                    track_id += 1;
                    let mut title = format!("{} {}", rng.pick(WORDS_A), rng.pick(WORDS_B));
                    if n == 0 {
                        title = (*title_of_single(title.as_str(), album_ref.title.as_str())).into();
                    }
                    let mut artists = vec![aref.clone()];
                    if rng.range(0, 6) == 0 {
                        let other = &ARTISTS[rng.range(0, ARTISTS.len() as u64) as usize];
                        if other.name != def.name {
                            let id = 1_000
                                + ARTISTS
                                    .iter()
                                    .position(|d| d.name == other.name)
                                    .unwrap_or(0) as Id;
                            artists.push(ArtistRef {
                                id,
                                name: other.name.into(),
                                picture: picture("artist", id),
                            });
                        }
                    }
                    Track {
                        id: track_id,
                        title,
                        version: (rng.range(0, 9) == 0).then(|| "Remastered".to_owned()),
                        artists,
                        album: album_ref.clone(),
                        duration_secs: rng.range(148, 292) as u32,
                        track_number: Some(n + 1),
                        disk_number: Some(1),
                        explicit: rng.range(0, 5) == 0,
                        isrc: Some(format!("FRX{:09}", track_id)),
                        gain_db: Some(-(rng.range(20, 90) as f32) / 10.0),
                        track_token: Some(format!("mock-token-{track_id}")),
                        available_qualities: vec![
                            AudioQuality::Mp3_128,
                            AudioQuality::Mp3_320,
                            AudioQuality::Flac,
                        ],
                        readable: true,
                        has_lyrics: rng.range(0, 5) != 0,
                        added_at: None,
                    }
                })
                .collect::<Vec<_>>();
            let album = Album {
                id: album_id,
                title: (*title).into(),
                artists: vec![aref.clone()],
                cover,
                release_date: Some((*date).into()),
                record_type: Some((*kind).into()),
                label: Some((*rng.pick(LABELS)).into()),
                fans: Some(def.fans / rng.range(8, 40)),
                tracks,
            };
            albums.push(album);
        }
        artist.albums = albums
            .iter()
            .filter(|al| al.artists.first().map(|a| a.id) == Some(artist_id))
            .cloned()
            .collect();
        artists.push(artist);
    }

    // Top tracks and related artists once every album exists.
    let all_tracks: Vec<Track> = albums.iter().flat_map(|a| a.tracks.clone()).collect();
    let refs: Vec<ArtistRef> = artists.iter().map(artist_ref).collect();
    for (i, artist) in artists.iter_mut().enumerate() {
        artist.top_tracks = all_tracks
            .iter()
            .filter(|t| t.artists.iter().any(|a| a.id == artist.id))
            .take(10)
            .cloned()
            .collect();
        artist.related = (1..=5)
            .map(|k| refs[(i + k * 3) % refs.len()].clone())
            .filter(|r| r.id != artist.id)
            .collect();
    }

    let user = User {
        id: 77,
        name: "Alex Martin".into(),
        picture: picture("user", 77),
        country: Some("FR".into()),
        offer_name: Some("Deezer Premium".into()),
        max_quality: AudioQuality::Flac,
        loved_tracks_playlist: Some(3_000),
    };
    let me = UserRef {
        id: user.id,
        name: user.name.clone(),
        picture: user.picture.clone(),
    };
    let deezer = UserRef {
        id: 1,
        name: "Deezer".into(),
        picture: picture("user", 1),
    };

    let catalog_tmp = Catalog {
        user: user.clone(),
        artists: artists.clone(),
        albums: albums.clone(),
        playlists: Vec::new(),
        podcasts: Vec::new(),
        mixes: Vec::new(),
        devices: Vec::new(),
    };
    let playlist_defs: &[(&str, &str, bool, usize)] = &[
        ("Coups de cœur", "Vos titres favoris.", true, 24),
        ("Chill du dimanche", "Pour ralentir le rythme.", false, 18),
        (
            "Focus profond",
            "Instrumental, sans distraction.",
            false,
            22,
        ),
        ("Running 170 BPM", "Gardez la cadence.", false, 20),
        (
            "Rap FR — L'essentiel",
            "Le meilleur du rap français.",
            false,
            25,
        ),
        ("Night Drive", "Synthwave et néons.", false, 16),
        ("Road trip 2026", "Les classiques de la voiture.", true, 19),
        ("Soirée chez Léa", "Ambiance garantie.", true, 21),
        ("Indie du moment", "Les guitares qui comptent.", false, 17),
        ("Piano & pluie", "Calme et mélancolie.", false, 14),
    ];
    let playlists = playlist_defs
        .iter()
        .enumerate()
        .map(|(i, (title, description, mine, count))| {
            let id = 3_000 + i as Id;
            let mut tracks = catalog_tmp.sample(id, *count);
            // Added over the months, in the playlist's order, a few days apart.
            let mut added = MOCK_NOW - 400 * DAY + id % 7 * DAY;
            for (n, t) in tracks.iter_mut().enumerate() {
                added += DAY * (1 + (id + n as Id * 5) % 11);
                t.added_at = Some(added);
            }
            Playlist {
                id,
                title: (*title).into(),
                description: Some((*description).into()),
                picture: picture("playlist", id),
                creator: Some(if *mine { me.clone() } else { deezer.clone() }),
                track_count: tracks.len() as u32,
                duration_secs: tracks.iter().map(|t| t.duration_secs).sum(),
                is_public: !mine,
                is_collaborative: false,
                is_loved_tracks: i == 0,
                tracks,
            }
        })
        .collect();

    let podcast_defs: &[(&str, &str)] = &[
        ("Le Code Source", "Une histoire de la tech, chaque semaine."),
        ("Sound Stories", "The stories behind the songs you love."),
        (
            "Les Pieds sur Terre Sonores",
            "Reportages, rencontres et voix.",
        ),
        (
            "Deep Focus FM",
            "Ambient conversations about creative work.",
        ),
    ];
    let podcasts = podcast_defs
        .iter()
        .enumerate()
        .map(|(i, (title, description))| {
            let id = 4_000 + i as Id;
            let episodes = (0..8)
                .map(|n| Episode {
                    id: 5_000 + (i * 100 + n) as Id,
                    title: format!("#{} — {} {}", 48 - n, rng.pick(WORDS_A), rng.pick(WORDS_B)),
                    description: Some((*description).into()),
                    podcast_id: id,
                    picture: picture("talk", id),
                    duration_secs: rng.range(1_200, 4_200) as u32,
                    release_date: Some(format!("2026-{:02}-{:02}", 12 - n / 4, 28 - (n * 3) % 27)),
                    stream_url: None,
                })
                .collect();
            Podcast {
                id,
                title: (*title).into(),
                description: Some((*description).into()),
                picture: picture("talk", id),
                episodes,
            }
        })
        .collect();

    let mixes = [
        ("flow", "Flow", "Votre musique, sans fin"),
        ("mix-chill", "Mix Chill", "Lune Rouge, Brume, Nora Vale…"),
        ("mix-energy", "Mix Énergie", "Atlas Kid, The Velvet Hours…"),
        (
            "mix-discover",
            "Mix Découverte",
            "De nouveaux artistes pour vous",
        ),
        ("mix-night", "Mix Nocturne", "Neon Harbor, Kaïs, Mira Sol…"),
        ("mix-focus", "Mix Focus", "Solène Marchetti, Brume…"),
    ]
    .iter()
    .enumerate()
    .map(|(i, (id, title, subtitle))| Mix {
        id: (*id).into(),
        title: (*title).into(),
        subtitle: Some((*subtitle).into()),
        picture: picture("misc", 9_000 + i as u64),
    })
    .collect();

    Catalog {
        user,
        artists,
        albums,
        playlists,
        podcasts,
        mixes,
        devices: vec![
            "Haut-parleurs (Realtek(R) Audio)".into(),
            "Casque (Bluetooth Headphones)".into(),
            "Écran DELL (NVIDIA High Definition Audio)".into(),
            "Interface USB (Scarlett 2i2)".into(),
        ],
    }
}

/// Singles and EPs lead with their title track.
fn title_of_single<'a>(generated: &'a str, album_title: &'a str) -> &'a str {
    if album_title.len() <= 14 {
        album_title
    } else {
        generated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_deterministic_and_consistent() {
        let a = build();
        let b = build();
        assert_eq!(a.albums, b.albums);
        assert!(a.tracks().count() > 100);
        for artist in &a.artists {
            assert!(!artist.albums.is_empty());
            assert!(!artist.top_tracks.is_empty());
        }
        let with_lyrics = a.tracks().find(|t| t.has_lyrics).unwrap();
        let lyrics = a.lyrics(with_lyrics.id).unwrap();
        assert!(lyrics
            .synced
            .windows(2)
            .all(|w| w[0].start_ms < w[1].start_ms));
    }
}
