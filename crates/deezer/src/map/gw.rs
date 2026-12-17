//! Private gateway (gw-light) objects.

use dz_core::{
    Album, AlbumRef, Artist, ArtistRef, AudioQuality, Episode, Item, Mix, Playlist, Podcast,
    SearchResults, Track, User, UserRef,
};
use serde_json::Value;

use super::{picture, plain_text, release_type};
use crate::json::JsonExt;
use crate::mix::MixKind;

/// What `deezer.getUserData` tells about the session.
#[derive(Clone)]
pub(crate) struct UserData {
    pub user: User,
    /// `checkForm`: the CSRF token every other gateway call needs.
    pub api_token: String,
    /// Needed by the media service.
    pub license_token: Option<String>,
    /// Formats the offer allows, best first.
    pub allowed: Vec<AudioQuality>,
}

/// `None` when the ARL was refused (Deezer answers with an anonymous user, `USER_ID` 0).
pub(crate) fn user_data(results: &Value) -> Option<UserData> {
    let u = results.field("USER")?;
    let id = u.u64_of("USER_ID").filter(|id| *id != 0)?;
    let api_token = results.str_of("checkForm")?;
    let options = u.field("OPTIONS");
    let opt = |key: &str| options.and_then(|o| o.bool_of(key)).unwrap_or(false);
    let sound = |key: &str| {
        options
            .and_then(|o| o.at(&["web_sound_quality", key]))
            .and_then(crate::json::as_bool)
            .unwrap_or(false)
    };
    let lossless = opt("web_lossless") || opt("mobile_lossless") || sound("lossless");
    let hq = lossless || opt("web_hq") || opt("mobile_hq") || sound("high");
    let mut allowed = Vec::new();
    if lossless {
        allowed.push(AudioQuality::Flac);
    }
    if hq {
        allowed.push(AudioQuality::Mp3_320);
    }
    allowed.push(AudioQuality::Mp3_128);
    let country = results
        .str_of("COUNTRY")
        .or_else(|| options.and_then(|o| o.str_of("license_country")));
    let user = User {
        id,
        name: u.str_of("BLOG_NAME").unwrap_or_default(),
        picture: picture(u.str_of("USER_PICTURE"), "user"),
        country,
        offer_name: results.str_of("OFFER_NAME"),
        max_quality: allowed[0],
        loved_tracks_playlist: u.u64_of("LOVEDTRACKS_ID").filter(|id| *id != 0),
    };
    Some(UserData {
        user,
        api_token,
        license_token: options.and_then(|o| o.str_of("license_token")),
        allowed,
    })
}

/// `results.data` (or `results` itself when it is the array) and `results.total`.
pub(crate) fn list(results: &Value) -> (&[Value], Option<u32>) {
    match results {
        Value::Array(a) => (a, None),
        _ => {
            let data = results.arr_of("data");
            (data, results.u32_of("total"))
        }
    }
}

/// The entries of a `{data, total}` block that `map` understands.
pub(crate) fn map_list<T>(results: &Value, map: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    list(results).0.iter().filter_map(map).collect()
}

/// The objects of a `{data, total}` block at `key`.
pub(crate) fn block<'a>(results: &'a Value, key: &str) -> (&'a [Value], Option<u32>) {
    match results.field(key) {
        Some(b) => list(b),
        None => (&[], None),
    }
}

pub(crate) fn artist_refs(v: &Value) -> Vec<ArtistRef> {
    let refs: Vec<ArtistRef> = v
        .arr_of("ARTISTS")
        .iter()
        .filter_map(|a| {
            Some(ArtistRef {
                id: a.u64_of("ART_ID")?,
                name: a.str_of("ART_NAME").unwrap_or_default(),
                picture: picture(a.str_of("ART_PICTURE"), "artist"),
            })
        })
        .collect();
    if !refs.is_empty() {
        return refs;
    }
    match v.u64_of("ART_ID") {
        Some(id) => vec![ArtistRef {
            id,
            name: v.str_of("ART_NAME").unwrap_or_default(),
            picture: picture(v.str_of("ART_PICTURE"), "artist"),
        }],
        None => Vec::new(),
    }
}

fn is_explicit(v: &Value) -> bool {
    if let Some(status) = v.at(&["EXPLICIT_TRACK_CONTENT", "EXPLICIT_LYRICS_STATUS"]) {
        // 1: explicit, 4: partially explicit.
        return matches!(crate::json::as_u64(status), Some(1 | 4));
    }
    v.bool_of("EXPLICIT_LYRICS").unwrap_or(false)
}

fn filesize(v: &Value, key: &str) -> bool {
    v.u64_of(key).is_some_and(|n| n > 0)
}

/// A song (`__TYPE__: "song"`). Episodes in mixed lists and user-uploaded tracks (negative ids)
/// give `None`. An unreadable track with a readable `FALLBACK` gives the fallback version, as the
/// web player does.
pub(crate) fn track(v: &Value) -> Option<Track> {
    if v.str_of("__TYPE__").is_some_and(|t| t != "song") {
        return None;
    }
    let mut t = track_only(v)?;
    if !t.readable {
        if let Some(alt) = v.field("FALLBACK").and_then(track_only) {
            if alt.readable {
                t = alt;
            }
        }
    }
    // In a playlist (`playlist.getSongs`, `deezer.pagePlaylist`): when the song was added.
    t.added_at = v.u64_of("DATE_ADD").filter(|d| *d != 0);
    Some(t)
}

fn track_only(v: &Value) -> Option<Track> {
    let id = v.u64_of("SNG_ID").filter(|id| *id != 0)?;
    let mut available = Vec::new();
    if filesize(v, "FILESIZE_FLAC") {
        available.push(AudioQuality::Flac);
    }
    if filesize(v, "FILESIZE_MP3_320") {
        available.push(AudioQuality::Mp3_320);
    }
    if filesize(v, "FILESIZE_MP3_128") || (available.is_empty() && filesize(v, "FILESIZE")) {
        available.push(AudioQuality::Mp3_128);
    }
    let readable = match v.field("RIGHTS") {
        Some(r) => {
            r.bool_of("STREAM_SUB_AVAILABLE").unwrap_or(false)
                || r.bool_of("STREAM_ADS_AVAILABLE").unwrap_or(false)
        }
        None => true,
    };
    Some(Track {
        id,
        title: v.str_of("SNG_TITLE").unwrap_or_default(),
        version: v.str_of("VERSION").map(|s| s.trim().to_owned()),
        artists: artist_refs(v),
        album: AlbumRef {
            id: v.u64_of("ALB_ID").unwrap_or_default(),
            title: v.str_of("ALB_TITLE").unwrap_or_default(),
            cover: picture(v.str_of("ALB_PICTURE"), "cover"),
        },
        duration_secs: v.u32_of("DURATION").unwrap_or_default(),
        track_number: v.u32_of("TRACK_NUMBER").filter(|n| *n != 0),
        disk_number: v.u32_of("DISK_NUMBER").filter(|n| *n != 0),
        explicit: is_explicit(v),
        isrc: v.str_of("ISRC"),
        gain_db: v.f32_of("GAIN"),
        track_token: v.str_of("TRACK_TOKEN"),
        available_qualities: available,
        readable,
        has_lyrics: v.u64_of("LYRICS_ID").is_some_and(|id| id != 0)
            || v.bool_of("HAS_LYRICS").unwrap_or(false),
        added_at: None,
    })
}

pub(crate) fn tracks(list: &[Value]) -> Vec<Track> {
    list.iter().filter_map(track).collect()
}

fn release_date(v: &Value) -> Option<String> {
    [
        "ORIGINAL_RELEASE_DATE",
        "PHYSICAL_RELEASE_DATE",
        "DIGITAL_RELEASE_DATE",
    ]
    .iter()
    .filter_map(|k| v.str_of(k))
    .find(|d| !d.starts_with("0000"))
}

pub(crate) fn album(v: &Value) -> Option<Album> {
    Some(Album {
        id: v.u64_of("ALB_ID").filter(|id| *id != 0)?,
        title: v.str_of("ALB_TITLE").unwrap_or_default(),
        artists: artist_refs(v),
        cover: picture(v.str_of("ALB_PICTURE"), "cover"),
        release_date: release_date(v),
        record_type: v.u64_of("TYPE").and_then(release_type),
        label: v.str_of("LABEL_NAME"),
        fans: v.u64_of("NB_FAN"),
        tracks: Vec::new(),
    })
}

/// `deezer.pageAlbum` results.
pub(crate) fn album_page(results: &Value) -> Option<Album> {
    let mut a = album(results.field("DATA")?)?;
    a.tracks = tracks(block(results, "SONGS").0);
    Some(a)
}

pub(crate) fn artist(v: &Value) -> Option<Artist> {
    Some(Artist {
        id: v.u64_of("ART_ID").filter(|id| *id != 0)?,
        name: v.str_of("ART_NAME").unwrap_or_default(),
        picture: picture(v.str_of("ART_PICTURE"), "artist"),
        fans: v.u64_of("NB_FAN"),
        ..Default::default()
    })
}

pub(crate) fn artist_ref(a: &Artist) -> ArtistRef {
    ArtistRef {
        id: a.id,
        name: a.name.clone(),
        picture: a.picture.clone(),
    }
}

/// `deezer.pageArtist` results.
pub(crate) fn artist_page(results: &Value) -> Option<Artist> {
    let mut a = artist(results.field("DATA")?)?;
    a.top_tracks = tracks(block(results, "TOP").0);
    a.albums = block(results, "ALBUMS")
        .0
        .iter()
        .filter_map(album)
        .collect();
    a.related = block(results, "RELATED_ARTISTS")
        .0
        .iter()
        .filter_map(artist)
        .map(|r| artist_ref(&r))
        .collect();
    a.bio = results
        .field("BIO")
        .and_then(|b| b.str_of("BIO").or_else(|| b.str_of("RESUME")))
        .and_then(|html| plain_text(&html));
    Some(a)
}

pub(crate) fn playlist(v: &Value) -> Option<Playlist> {
    let creator = v
        .u64_of("PARENT_USER_ID")
        .filter(|id| *id != 0)
        .map(|id| UserRef {
            id,
            name: v.str_of("PARENT_USERNAME").unwrap_or_default(),
            picture: picture(v.str_of("PARENT_USER_PICTURE"), "user"),
        });
    // 0: public, 1: private, 2: collaborative (visible to everyone, search lists them).
    let status = v.u64_of("STATUS").unwrap_or(0);
    Some(Playlist {
        id: v.u64_of("PLAYLIST_ID").filter(|id| *id != 0)?,
        title: v.str_of("TITLE").unwrap_or_default(),
        description: v.str_of("DESCRIPTION"),
        picture: picture(
            v.str_of("PLAYLIST_PICTURE"),
            &v.str_of("PICTURE_TYPE")
                .unwrap_or_else(|| "playlist".to_owned()),
        ),
        creator,
        track_count: v.u32_of("NB_SONG").unwrap_or_default(),
        duration_secs: v.u32_of("DURATION").unwrap_or_default(),
        is_public: status != 1,
        is_collaborative: status == 2 || v.bool_of("COLLABORATIVE").unwrap_or(false),
        is_loved_tracks: v.bool_of("IS_LOVED_TRACK").unwrap_or(false),
        tracks: Vec::new(),
    })
}

/// `deezer.pagePlaylist` results.
pub(crate) fn playlist_page(results: &Value) -> Option<Playlist> {
    let mut p = playlist(results.field("DATA")?)?;
    let (songs, total) = block(results, "SONGS");
    p.tracks = tracks(songs);
    if let Some(total) = total {
        p.track_count = p.track_count.max(total);
    }
    Some(p)
}

pub(crate) fn podcast(v: &Value) -> Option<Podcast> {
    Some(Podcast {
        id: v.u64_of("SHOW_ID").filter(|id| *id != 0)?,
        title: v.str_of("SHOW_NAME").unwrap_or_default(),
        description: v.str_of("SHOW_DESCRIPTION").and_then(|d| plain_text(&d)),
        picture: picture(v.str_of("SHOW_ART_MD5"), "talk"),
        episodes: Vec::new(),
    })
}

pub(crate) fn episode(v: &Value) -> Option<Episode> {
    Some(Episode {
        id: v.u64_of("EPISODE_ID").filter(|id| *id != 0)?,
        title: v.str_of("EPISODE_TITLE").unwrap_or_default(),
        description: v.str_of("EPISODE_DESCRIPTION").and_then(|d| plain_text(&d)),
        podcast_id: v.u64_of("SHOW_ID").unwrap_or_default(),
        picture: picture(
            v.str_of("EPISODE_IMAGE_MD5")
                .or_else(|| v.str_of("SHOW_ART_MD5")),
            "talk",
        ),
        duration_secs: v.u32_of("DURATION").unwrap_or_default(),
        release_date: v.str_of("EPISODE_PUBLISHED_TIMESTAMP"),
        stream_url: v
            .str_of("EPISODE_DIRECT_STREAM_URL")
            .or_else(|| v.str_of("EPISODE_URL")),
    })
}

/// `deezer.pageShow` results.
pub(crate) fn show_page(results: &Value) -> Option<Podcast> {
    let mut p = podcast(results.field("DATA")?)?;
    p.episodes = block(results, "EPISODES")
        .0
        .iter()
        .filter_map(episode)
        .collect();
    Some(p)
}

/// Any object carrying a `__TYPE__`.
pub(crate) fn item(v: &Value) -> Option<Item> {
    match v.str_of("__TYPE__")?.as_str() {
        "song" => track(v).map(Item::Track),
        "album" => album(v).map(Item::Album),
        "artist" => artist(v).map(Item::Artist),
        "playlist" => playlist(v).map(Item::Playlist),
        "show" => podcast(v).map(Item::Podcast),
        "episode" => episode(v).map(Item::Episode),
        "radio" => Some(Item::Mix(Mix {
            id: MixKind::Radio(v.u64_of("RADIO_ID")?).id(),
            title: v.str_of("TITLE").unwrap_or_default(),
            subtitle: v.str_of("DESCRIPTION"),
            picture: picture(v.str_of("RADIO_PICTURE"), "misc"),
        })),
        _ => None,
    }
}

/// `deezer.pageSearch` results.
pub(crate) fn search(results: &Value) -> SearchResults {
    SearchResults {
        top: results.arr_of("TOP_RESULT").iter().find_map(item),
        tracks: tracks(block(results, "TRACK").0),
        albums: block(results, "ALBUM").0.iter().filter_map(album).collect(),
        artists: block(results, "ARTIST")
            .0
            .iter()
            .filter_map(artist)
            .collect(),
        playlists: block(results, "PLAYLIST")
            .0
            .iter()
            .filter_map(playlist)
            .collect(),
        podcasts: block(results, "SHOW")
            .0
            .iter()
            .filter_map(podcast)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixture;

    #[test]
    fn user_data_premium() {
        let v = fixture("gw_user_data.json");
        let d = user_data(&v["results"]).expect("signed in");
        assert_eq!(d.user.id, 1_234_567_890);
        assert_eq!(d.user.name, "dz-tester");
        assert_eq!(d.user.picture.kind, "user");
        assert_eq!(d.user.country.as_deref(), Some("FR"));
        assert_eq!(d.user.offer_name.as_deref(), Some("Deezer Premium"));
        assert_eq!(d.user.max_quality, AudioQuality::Flac);
        assert_eq!(d.user.loved_tracks_playlist, Some(9_876_543_210));
        assert_eq!(d.api_token, "fixture-api-token");
        assert_eq!(d.license_token.as_deref(), Some("fixture-license-token"));
        assert_eq!(
            d.allowed,
            [
                AudioQuality::Flac,
                AudioQuality::Mp3_320,
                AudioQuality::Mp3_128
            ]
        );
    }

    #[test]
    fn user_data_free_and_anonymous() {
        let v = fixture("gw_user_data_free.json");
        let d = user_data(&v["results"]).unwrap();
        assert_eq!(d.user.max_quality, AudioQuality::Mp3_128);
        assert_eq!(d.allowed, [AudioQuality::Mp3_128]);
        let v = fixture("gw_user_data_invalid.json");
        assert!(user_data(&v["results"]).is_none());
    }

    #[test]
    fn album_page_maps_album_and_songs() {
        let v = fixture("gw_page_album.json");
        let a = album_page(&v["results"]).unwrap();
        assert_eq!(a.id, 302_127);
        assert_eq!(a.title, "Discovery");
        assert_eq!(a.artists.len(), 1);
        assert_eq!(a.artists[0].name, "Daft Punk");
        assert_eq!(a.cover.md5, "2e018122cb56986277102d2041a592c8");
        assert_eq!(a.cover.kind, "cover");
        assert_eq!(a.release_date.as_deref(), Some("2001-03-07"));
        assert_eq!(a.record_type.as_deref(), Some("album"));
        assert_eq!(a.label.as_deref(), Some("Parlophone (France)"));
        assert_eq!(a.fans, Some(1_234_567));
        assert_eq!(a.tracks.len(), 2);

        let t = &a.tracks[0];
        assert_eq!(t.id, 3_135_553);
        assert_eq!(t.title, "One More Time");
        assert_eq!(t.version, None);
        assert_eq!(t.duration_secs, 320);
        assert_eq!(t.track_number, Some(1));
        assert_eq!(t.disk_number, Some(1));
        assert!(!t.explicit);
        assert_eq!(t.isrc.as_deref(), Some("GBDUW0000053"));
        assert_eq!(t.gain_db, Some(-12.4));
        assert_eq!(t.track_token.as_deref(), Some("fixture-track-token-1"));
        assert_eq!(
            t.available_qualities,
            [
                AudioQuality::Flac,
                AudioQuality::Mp3_320,
                AudioQuality::Mp3_128
            ]
        );
        assert!(t.readable);
        assert!(t.has_lyrics);
        assert_eq!(t.album.id, 302_127);
        assert_eq!(t.artists[0].id, 27);

        let t2 = &a.tracks[1];
        assert_eq!(t2.version.as_deref(), Some("(Radio Edit)"));
        assert!(t2.explicit, "EXPLICIT_LYRICS_STATUS 1");
        assert_eq!(t2.available_qualities, [AudioQuality::Mp3_128]);
        assert!(!t2.has_lyrics);
        assert_eq!(t2.artists.len(), 2, "ARTISTS array wins over ART_ID");
    }

    #[test]
    fn unreadable_track_uses_fallback() {
        let v = fixture("gw_song_fallback.json");
        let t = track(&v["results"]).unwrap();
        assert_eq!(t.id, 1_111_112, "the readable fallback version");
        assert!(t.readable);
        let v = serde_json::json!({"__TYPE__": "episode", "EPISODE_ID": "1"});
        assert!(track(&v).is_none());
        let v = serde_json::json!({"SNG_ID": "-123", "SNG_TITLE": "uploaded"});
        assert!(track(&v).is_none());
    }

    #[test]
    fn artist_page_maps_everything() {
        let v = fixture("gw_page_artist.json");
        let a = artist_page(&v["results"]).unwrap();
        assert_eq!(a.id, 27);
        assert_eq!(a.name, "Daft Punk");
        assert_eq!(a.picture.kind, "artist");
        assert_eq!(a.fans, Some(4_500_000));
        assert_eq!(a.top_tracks.len(), 1);
        assert_eq!(a.albums.len(), 2);
        assert_eq!(a.albums[1].record_type.as_deref(), Some("single"));
        assert_eq!(a.related.len(), 2);
        assert_eq!(a.related[0].name, "Justice");
        assert_eq!(
            a.bio.as_deref(),
            Some("French electronic duo.\n\nThomas & Guy-Manuel."),
            "HTML made plain"
        );
    }

    #[test]
    fn playlist_page_maps_playlist_and_songs() {
        let v = fixture("gw_page_playlist.json");
        let p = playlist_page(&v["results"]).unwrap();
        assert_eq!(p.id, 1_479_458_365);
        assert_eq!(p.title, "Electro Classics");
        assert_eq!(p.description.as_deref(), Some("The essentials."));
        assert_eq!(p.picture.kind, "playlist");
        assert_eq!(p.creator.as_ref().unwrap().name, "Deezer Electro");
        assert_eq!(p.track_count, 120);
        assert_eq!(p.duration_secs, 28_800);
        assert!(p.is_public);
        assert!(!p.is_collaborative);
        assert_eq!(p.tracks.len(), 2, "the episode entry is skipped");
    }

    #[test]
    fn songs_of_a_playlist_say_when_they_were_added() {
        let song = |extra: Value| {
            let mut v = serde_json::json!({
                "__TYPE__": "song",
                "SNG_ID": "3135556",
                "SNG_TITLE": "Harder, Better, Faster, Stronger",
                "FALLBACK": { "SNG_ID": "3135557", "SNG_TITLE": "Harder (alt)" },
            });
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            track(&v).unwrap()
        };
        let added = song(serde_json::json!({ "DATE_ADD": 1_765_000_000 }));
        assert_eq!(added.added_at, Some(1_765_000_000));
        let as_text = song(serde_json::json!({ "DATE_ADD": "1764000000" }));
        assert_eq!(as_text.added_at, Some(1_764_000_000));
        assert_eq!(song(serde_json::json!({})).added_at, None);
        assert_eq!(song(serde_json::json!({ "DATE_ADD": 0 })).added_at, None);
        // The fallback version keeps the date of the song it stands for.
        let fallback = song(serde_json::json!({
            "DATE_ADD": 1_700_000_000,
            "RIGHTS": { "STREAM_SUB_AVAILABLE": false },
            "FALLBACK": { "SNG_ID": "3135557", "SNG_TITLE": "Harder (alt)" },
        }));
        assert_eq!(fallback.id, 3_135_557);
        assert_eq!(fallback.added_at, Some(1_700_000_000));
    }

    #[test]
    fn show_page_maps_podcast_and_episodes() {
        let v = fixture("gw_page_show.json");
        let p = show_page(&v["results"]).unwrap();
        assert_eq!(p.id, 1_234);
        assert_eq!(p.title, "Tech Talk");
        assert_eq!(p.picture.kind, "talk");
        assert_eq!(p.episodes.len(), 2);
        let e = &p.episodes[0];
        assert_eq!(e.id, 5_001);
        assert_eq!(e.podcast_id, 1_234);
        assert_eq!(e.duration_secs, 1_800);
        assert_eq!(e.release_date.as_deref(), Some("2026-11-02 06:00:00"));
        assert_eq!(
            e.stream_url.as_deref(),
            Some("https://podcasts.example.com/ep1.mp3")
        );
        assert_eq!(e.picture.md5, "aaaabbbbccccddddeeeeffff00001111");
        assert_eq!(
            p.episodes[1].picture.md5, "0123456789abcdef0123456789abcdef",
            "show art fallback"
        );
    }

    #[test]
    fn search_maps_every_block() {
        let v = fixture("gw_page_search.json");
        let s = search(&v["results"]);
        assert!(matches!(s.top, Some(Item::Artist(ref a)) if a.id == 27));
        assert_eq!(s.tracks.len(), 2);
        assert_eq!(s.albums.len(), 1);
        assert_eq!(s.artists.len(), 1);
        assert_eq!(s.playlists.len(), 2);
        let user_made = &s.playlists[1];
        assert_eq!(user_made.picture.kind, "cover");
        assert_eq!(user_made.picture.md5.len(), 4 * 32 + 3, "a mosaic");
        assert!(user_made.is_collaborative && user_made.is_public);
        assert_eq!(s.podcasts.len(), 1);
    }

    #[test]
    fn search_music_list() {
        let v = fixture("gw_search_music_tracks.json");
        let (data, total) = list(&v["results"]);
        assert_eq!(total, Some(300));
        assert_eq!(tracks(data).len(), 2);
    }

    #[test]
    fn radio_item() {
        let v = serde_json::json!({"__TYPE__": "radio", "RADIO_ID": "30771", "TITLE": "Electro", "RADIO_PICTURE": "abcdef0123456789"});
        match item(&v) {
            Some(Item::Mix(m)) => {
                assert_eq!(m.id, "radio:30771");
                assert_eq!(m.title, "Electro");
            }
            other => panic!("{other:?}"),
        }
    }
}
