//! Tests against the real Deezer. Ignored by default; run them with an ARL:
//!
//! ```sh
//! DEEZER_ARL=... cargo test -p dz-deezer --test live -- --ignored --test-threads=1
//! ```
//!
//! `playlist_round_trip` creates, edits and deletes a private playlist on the account.

use std::io::{Read, Seek, SeekFrom};

use dz_core::{AudioQuality, Item};
use dz_deezer::{Error, Favorite, MixKind, Session, StreamFormat};

/// "Harder, Better, Faster, Stronger" by Daft Punk.
const TRACK: u64 = 3_135_556;
/// "Discovery" by Daft Punk.
const ALBUM: u64 = 302_127;
const ARTIST: u64 = 27;

async fn session() -> Session {
    let arl = std::env::var("DEEZER_ARL").expect("set DEEZER_ARL to run the live tests");
    Session::from_arl(arl)
        .await
        .expect("sign in with DEEZER_ARL")
}

#[tokio::test]
#[ignore = "needs network"]
async fn invalid_arl_is_a_typed_error() {
    let err = Session::from_arl("0000000000000000000000000000000000000000")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArl), "{err:?}");
}

#[tokio::test]
#[ignore = "needs DEEZER_ARL"]
async fn signs_in() {
    let s = session().await;
    let user = s.user();
    assert_ne!(user.id, 0);
    assert!(!s.allowed_qualities().is_empty());
    assert!(!format!("{s:?}").contains(s.arl()));
}

#[tokio::test]
#[ignore = "needs DEEZER_ARL"]
async fn catalogue() {
    let s = session().await;
    let results = s.search("daft punk").await.unwrap();
    assert!(!results.tracks.is_empty());
    assert!(!results.artists.is_empty());
    let page = s.search_tracks("daft punk", 0, 10).await.unwrap();
    assert!(!page.items.is_empty());
    assert!(page.next_start().is_some());

    let album = s.album(ALBUM).await.unwrap();
    assert_eq!(album.title, "Discovery");
    assert!(album.tracks.len() >= 10);
    assert!(album.tracks.iter().all(|t| t.track_token.is_some()));

    let artist = s.artist(ARTIST).await.unwrap();
    assert_eq!(artist.name, "Daft Punk");
    assert!(!artist.top_tracks.is_empty());
    let disco = s.artist_discography(ARTIST, 0, 20).await.unwrap();
    assert!(!disco.items.is_empty());
    assert!(!s.artist_related(ARTIST).await.unwrap().is_empty());

    let playlist_id = results.playlists.first().expect("a playlist result").id;
    let playlist = s.playlist(playlist_id).await.unwrap();
    assert!(!playlist.tracks.is_empty());

    let track = s.track(TRACK).await.unwrap();
    assert!(track.track_token.is_some());
    assert!(!track.available_qualities.is_empty());
}

#[tokio::test]
#[ignore = "needs DEEZER_ARL"]
async fn pages_and_mixes() {
    let s = session().await;
    let home = s.home().await.unwrap();
    assert!(!home.is_empty());
    let explore = s.explore().await.unwrap();
    assert!(!explore.is_empty());
    if let Some(target) = explore
        .iter()
        .flat_map(|sec| &sec.items)
        .find_map(|i| match i {
            Item::Mix(m) => match MixKind::parse(&m.id) {
                Some(MixKind::Page(target)) => Some(target),
                _ => None,
            },
            _ => None,
        })
    {
        assert!(
            !s.page(&target).await.unwrap().is_empty(),
            "channel {target}"
        );
    }
    assert!(!s.charts().await.unwrap().is_empty());
    assert!(!s.flow(None).await.unwrap().is_empty());
    assert!(!s.track_mix(TRACK).await.unwrap().is_empty());
    assert!(!s.artist_mix(ARTIST).await.unwrap().is_empty());
    assert!(!s.recommendations().await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "needs DEEZER_ARL"]
async fn library_reads() {
    let s = session().await;
    s.favorite_track_ids().await.unwrap();
    s.favorite_albums().await.unwrap();
    s.favorite_artists().await.unwrap();
    s.favorite_playlists().await.unwrap();
    s.favorite_podcasts().await.unwrap();
    s.history().await.unwrap();
}

#[tokio::test]
#[ignore = "needs DEEZER_ARL"]
async fn lyrics() {
    let s = session().await;
    let lyrics = s
        .lyrics(TRACK)
        .await
        .unwrap()
        .expect("this track has lyrics");
    assert!(lyrics.plain.is_some() || !lyrics.synced.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs DEEZER_ARL"]
async fn media_and_stream() {
    let s = session().await;
    let track = s.track(TRACK).await.unwrap();
    let media = s.media_url(&track, AudioQuality::Flac).await.unwrap();
    assert!(media.url.starts_with("https://"));
    assert!(s.allowed_qualities().contains(&media.quality));

    let stream = s.open_track(&track, media.quality).await.unwrap();
    let format = stream.format();
    let len = stream.len().expect("CDN gives the length");
    tokio::task::spawn_blocking(move || {
        let mut stream = stream;
        let mut head = [0u8; 4];
        stream.read_exact(&mut head).unwrap();
        match format {
            StreamFormat::Flac => assert_eq!(&head, b"fLaC"),
            _ => assert!(
                &head[..3] == b"ID3" || (head[0] == 0xFF && head[1] & 0xE0 == 0xE0),
                "{head:02x?}"
            ),
        }
        stream.seek(SeekFrom::Start(len / 2)).unwrap();
        let mut mid = vec![0u8; 100_000];
        stream.read_exact(&mut mid).unwrap();
        stream.seek(SeekFrom::End(-10)).unwrap();
        let mut tail = Vec::new();
        stream.read_to_end(&mut tail).unwrap();
        assert_eq!(tail.len(), 10);
    })
    .await
    .unwrap();

    let mut enc = s.open_encrypted(&track, media.quality, 0).await.unwrap();
    assert_eq!(enc.track_id, media.track_id);
    let first = enc.next_chunk().await.unwrap().unwrap();
    assert!(!first.is_empty());

    let picture = s.fetch_picture(&track.album.cover, 250).await.unwrap();
    assert_eq!(&picture[..2], &[0xFF, 0xD8], "JPEG");
}

#[tokio::test]
#[ignore = "needs DEEZER_ARL"]
async fn podcasts() {
    let s = session().await;
    let found = s.search_podcasts("news", 0, 5).await.unwrap();
    let podcast = found.items.first().expect("a podcast");
    let p = s.podcast(podcast.id).await.unwrap();
    assert!(!p.episodes.is_empty());
}

#[tokio::test]
#[ignore = "needs DEEZER_ARL; modifies the account"]
async fn playlist_round_trip() {
    let s = session().await;
    let id = s
        .create_playlist("dz-deezer live test", Some("temporary"), false, &[TRACK])
        .await
        .unwrap();
    s.rename_playlist(id, "dz-deezer live test (renamed)")
        .await
        .unwrap();
    s.add_to_playlist(id, &[3_135_553]).await.unwrap();
    s.remove_from_playlist(id, &[TRACK]).await.unwrap();
    let p = s.playlist(id).await.unwrap();
    assert_eq!(p.title, "dz-deezer live test (renamed)");
    assert!(p.tracks.iter().any(|t| t.id == 3_135_553));
    s.delete_playlist(id).await.unwrap();

    let was_favorite = s.favorite_track_ids().await.unwrap().contains(&TRACK);
    if !was_favorite {
        s.add_favorite(Favorite::Track(TRACK)).await.unwrap();
        assert!(s.favorite_track_ids().await.unwrap().contains(&TRACK));
        s.remove_favorite(Favorite::Track(TRACK)).await.unwrap();
    }
    let track = s.track(TRACK).await.unwrap();
    s.log_listen(&track, AudioQuality::Mp3_128).await.unwrap();
}
