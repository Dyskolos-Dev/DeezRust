//! Public API (api.deezer.com) objects.

use dz_core::{
    Album, AlbumRef, Artist, ArtistRef, Episode, Item, Picture, Playlist, Podcast, Section, Track,
    UserRef,
};
use serde_json::Value;

use super::{picture, picture_from_url, plain_text};
use crate::json::JsonExt;

/// `md5_image` with a known kind, else the md5 found in one of the CDN URL fields.
fn api_picture(v: &Value, kind: &str, url_keys: &[&str]) -> Picture {
    if let Some(md5) = v.str_of("md5_image") {
        return picture(Some(md5), kind);
    }
    url_keys
        .iter()
        .filter_map(|k| v.str_of(k))
        .find_map(|url| picture_from_url(&url))
        .unwrap_or_default()
}

const COVER_URLS: [&str; 5] = [
    "cover_medium",
    "cover_small",
    "cover_big",
    "cover_xl",
    "cover",
];
const PICTURE_URLS: [&str; 5] = [
    "picture_medium",
    "picture_small",
    "picture_big",
    "picture_xl",
    "picture",
];

pub(crate) fn artist_ref(v: &Value) -> Option<ArtistRef> {
    Some(ArtistRef {
        id: v.u64_of("id").filter(|id| *id != 0)?,
        name: v.str_of("name").unwrap_or_default(),
        picture: picture_url_only(v, "artist"),
    })
}

/// Artists, users and podcasts: `md5_image` is not always there, their URL fields are.
fn picture_url_only(v: &Value, kind: &str) -> Picture {
    let mut p = api_picture(v, kind, &PICTURE_URLS);
    if !p.md5.is_empty() {
        p.kind = kind.to_owned();
    }
    p
}

fn artist_refs(v: &Value) -> Vec<ArtistRef> {
    let contributors: Vec<ArtistRef> = v
        .arr_of("contributors")
        .iter()
        .filter_map(artist_ref)
        .collect();
    if !contributors.is_empty() {
        return contributors;
    }
    v.field("artist").and_then(artist_ref).into_iter().collect()
}

fn album_ref(v: &Value) -> Option<AlbumRef> {
    Some(AlbumRef {
        id: v.u64_of("id")?,
        title: v.str_of("title").unwrap_or_default(),
        cover: api_picture(v, "cover", &COVER_URLS),
    })
}

/// A public track. It has no track token: [`crate::Session::media_url`] fetches one.
pub(crate) fn track(v: &Value) -> Option<Track> {
    if v.str_of("type").is_some_and(|t| t != "track") {
        return None;
    }
    let id = v.u64_of("id").filter(|id| *id != 0)?;
    let mut album = v.field("album").and_then(album_ref).unwrap_or_default();
    if album.cover.md5.is_empty() {
        // A track's md5_image is its album cover.
        album.cover = picture(v.str_of("md5_image"), "cover");
    }
    let version = v.str_of("title_version").map(|s| s.trim().to_owned());
    Some(Track {
        id,
        title: v
            .str_of("title_short")
            .or_else(|| v.str_of("title"))
            .unwrap_or_default(),
        version: version.filter(|s| !s.is_empty()),
        artists: artist_refs(v),
        album,
        duration_secs: v.u32_of("duration").unwrap_or_default(),
        track_number: v.u32_of("track_position").filter(|n| *n != 0),
        disk_number: v.u32_of("disk_number").filter(|n| *n != 0),
        explicit: v.bool_of("explicit_lyrics").unwrap_or(false),
        isrc: v.str_of("isrc"),
        gain_db: v.f32_of("gain"),
        track_token: None,
        available_qualities: Vec::new(),
        readable: v.bool_of("readable").unwrap_or(true),
        has_lyrics: false,
        // In a playlist's track list.
        added_at: v.u64_of("time_add").filter(|d| *d != 0),
    })
}

pub(crate) fn tracks(list: &[Value]) -> Vec<Track> {
    list.iter().filter_map(track).collect()
}

pub(crate) fn album(v: &Value) -> Option<Album> {
    let id = v.u64_of("id").filter(|id| *id != 0)?;
    let cover = api_picture(v, "cover", &COVER_URLS);
    let title = v.str_of("title").unwrap_or_default();
    let parent = AlbumRef {
        id,
        title: title.clone(),
        cover: cover.clone(),
    };
    let tracks = v
        .at(&["tracks", "data"])
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(track)
                .map(|mut t| {
                    if t.album.id == 0 {
                        t.album = parent.clone();
                    }
                    t
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Album {
        id,
        title,
        artists: artist_refs(v),
        cover,
        release_date: v.str_of("release_date"),
        record_type: v.str_of("record_type"),
        label: v.str_of("label"),
        fans: v.u64_of("fans"),
        tracks,
    })
}

pub(crate) fn artist(v: &Value) -> Option<Artist> {
    Some(Artist {
        id: v.u64_of("id").filter(|id| *id != 0)?,
        name: v.str_of("name").unwrap_or_default(),
        picture: picture_url_only(v, "artist"),
        fans: v.u64_of("nb_fan"),
        ..Default::default()
    })
}

pub(crate) fn user_ref(v: &Value) -> Option<UserRef> {
    Some(UserRef {
        id: v.u64_of("id").filter(|id| *id != 0)?,
        name: v.str_of("name").unwrap_or_default(),
        picture: picture_url_only(v, "user"),
    })
}

pub(crate) fn playlist(v: &Value) -> Option<Playlist> {
    let kind = v
        .str_of("picture_type")
        .unwrap_or_else(|| "playlist".to_owned());
    // With md5_image the kind is picture_type; from a URL the kind is in the URL.
    let pic = api_picture(v, &kind, &PICTURE_URLS);
    Some(Playlist {
        id: v.u64_of("id").filter(|id| *id != 0)?,
        title: v.str_of("title").unwrap_or_default(),
        description: v.str_of("description"),
        picture: pic,
        creator: v
            .field("creator")
            .or_else(|| v.field("user"))
            .and_then(user_ref),
        track_count: v.u32_of("nb_tracks").unwrap_or_default(),
        duration_secs: v.u32_of("duration").unwrap_or_default(),
        is_public: v.bool_of("public").unwrap_or(true),
        is_collaborative: v.bool_of("collaborative").unwrap_or(false),
        is_loved_tracks: v.bool_of("is_loved_track").unwrap_or(false),
        tracks: v
            .at(&["tracks", "data"])
            .and_then(Value::as_array)
            .map(|l| tracks(l))
            .unwrap_or_default(),
    })
}

pub(crate) fn podcast(v: &Value) -> Option<Podcast> {
    Some(Podcast {
        id: v.u64_of("id").filter(|id| *id != 0)?,
        title: v.str_of("title").unwrap_or_default(),
        description: v.str_of("description").and_then(|d| plain_text(&d)),
        picture: picture_url_only(v, "talk"),
        episodes: Vec::new(),
    })
}

pub(crate) fn episode(v: &Value) -> Option<Episode> {
    Some(Episode {
        id: v.u64_of("id").filter(|id| *id != 0)?,
        title: v.str_of("title").unwrap_or_default(),
        description: v.str_of("description").and_then(|d| plain_text(&d)),
        podcast_id: v
            .at(&["podcast", "id"])
            .and_then(crate::json::as_u64)
            .unwrap_or_default(),
        picture: picture_url_only(v, "talk"),
        duration_secs: v.u32_of("duration").unwrap_or_default(),
        release_date: v.str_of("release_date"),
        stream_url: None,
    })
}

/// Any public object, by its `type`.
pub(crate) fn item(v: &Value) -> Option<Item> {
    match v.str_of("type")?.as_str() {
        "track" => track(v).map(Item::Track),
        "album" => album(v).map(Item::Album),
        "artist" => artist(v).map(Item::Artist),
        "playlist" => playlist(v).map(Item::Playlist),
        "podcast" => podcast(v).map(Item::Podcast),
        "episode" => episode(v).map(Item::Episode),
        _ => None,
    }
}

/// `/chart/0` → one section per kind.
pub(crate) fn chart_sections(v: &Value) -> Vec<Section> {
    [
        ("tracks", "Top tracks"),
        ("albums", "Top albums"),
        ("artists", "Top artists"),
        ("playlists", "Top playlists"),
        ("podcasts", "Top podcasts"),
    ]
    .iter()
    .filter_map(|(key, title)| {
        let items: Vec<Item> = v
            .at(&[key, "data"])?
            .as_array()?
            .iter()
            .filter_map(item)
            .collect();
        (!items.is_empty()).then(|| Section {
            title: (*title).to_owned(),
            subtitle: None,
            items,
        })
    })
    .collect()
}

/// A list response (`{data, total, next}`) as items + total.
pub(crate) fn list(v: &Value) -> (&[Value], Option<u32>) {
    (v.arr_of("data"), v.u32_of("total"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixture;

    #[test]
    fn album_with_tracks() {
        let v = fixture("api_album.json");
        let a = album(&v).unwrap();
        assert_eq!(a.id, 302_127);
        assert_eq!(a.title, "Discovery");
        assert_eq!(a.cover.md5, "2e018122cb56986277102d2041a592c8");
        assert_eq!(a.cover.kind, "cover");
        assert_eq!(a.record_type.as_deref(), Some("album"));
        assert_eq!(a.label.as_deref(), Some("Parlophone (France)"));
        assert_eq!(a.fans, Some(1_234_567));
        assert_eq!(a.artists[0].name, "Daft Punk");
        assert_eq!(a.artists[0].picture.md5, "f2bc007e9133c946ac3c3907ddc5d2ea");
        assert_eq!(a.tracks.len(), 2);
        let t = &a.tracks[1];
        assert_eq!(t.id, 3_135_556);
        assert_eq!(t.title, "Harder, Better, Faster, Stronger");
        assert_eq!(t.version.as_deref(), Some("(Live)"));
        assert_eq!(t.album.id, 302_127, "album ref filled from the parent");
        assert!(t.track_token.is_none());
        assert!(t.explicit);
    }

    #[test]
    fn chart_has_sections() {
        let v = fixture("api_chart.json");
        let s = chart_sections(&v);
        let titles: Vec<&str> = s.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Top tracks",
                "Top albums",
                "Top artists",
                "Top playlists",
                "Top podcasts"
            ]
        );
        match &s[0].items[0] {
            Item::Track(t) => {
                assert_eq!(t.id, 3_135_556);
                assert_eq!(t.album.cover.md5, "2e018122cb56986277102d2041a592c8");
                assert_eq!(t.artists[0].id, 27);
            }
            other => panic!("{other:?}"),
        }
        match &s[3].items[0] {
            Item::Playlist(p) => {
                assert_eq!(p.creator.as_ref().unwrap().name, "Deezer Charts");
                assert_eq!(p.picture.kind, "playlist");
                assert_eq!(p.track_count, 50);
            }
            other => panic!("{other:?}"),
        }
        match &s[4].items[0] {
            Item::Podcast(p) => assert_eq!(p.picture.kind, "talk"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn search_list() {
        let v = fixture("api_search_track.json");
        let (data, total) = list(&v);
        assert_eq!(total, Some(812));
        let t = tracks(data);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].title, "One More Time");
    }
}
