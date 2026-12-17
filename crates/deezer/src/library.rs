//! The user's library: favourites, own playlists, listening history, listen logging.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use dz_core::{Album, Artist, AudioQuality, Id, Playlist, Podcast, Track};
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::json::JsonExt;
use crate::map::{api, gw};
use crate::Session;

/// Something that can be added to or removed from the favourites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Favorite {
    Track(Id),
    Album(Id),
    Artist(Id),
    Playlist(Id),
}

impl Favorite {
    fn add_call(self) -> (&'static str, Value) {
        match self {
            Favorite::Track(id) => ("favorite_song.add", json!({ "SNG_ID": id })),
            Favorite::Album(id) => ("album.addFavorite", json!({ "ALB_ID": id })),
            Favorite::Artist(id) => ("artist.addFavorite", json!({ "ART_ID": id })),
            Favorite::Playlist(id) => ("playlist.addFavorite", json!({ "PARENT_PLAYLIST_ID": id })),
        }
    }

    fn remove_call(self) -> (&'static str, Value) {
        match self {
            Favorite::Track(id) => ("favorite_song.remove", json!({ "SNG_ID": id })),
            Favorite::Album(id) => ("album.deleteFavorite", json!({ "ALB_ID": id })),
            Favorite::Artist(id) => ("artist.deleteFavorite", json!({ "ART_ID": id })),
            Favorite::Playlist(id) => ("playlist.deleteFavorite", json!({ "PLAYLIST_ID": id })),
        }
    }
}

/// Changes to a playlist's details; `None` keeps the current value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaylistEdit {
    pub title: Option<String>,
    pub description: Option<String>,
    pub public: Option<bool>,
}

/// Playlist `status` on the gateway.
fn playlist_status(public: bool) -> u8 {
    if public {
        0
    } else {
        1
    }
}

/// `playlist.update` parameters. The gateway takes the three fields together: those `edit`
/// leaves out are sent as they are now (`current` is the playlist's `DATA`), so that renaming a
/// private playlist can neither publish it nor drop its description.
fn update_params(id: Id, edit: &PlaylistEdit, current: &Value) -> Result<Value> {
    let title = edit
        .title
        .clone()
        .or_else(|| current.str_of("TITLE"))
        .ok_or_else(|| Error::Decode("playlist without TITLE".to_owned()))?;
    let description = edit
        .description
        .clone()
        .or_else(|| current.str_of("DESCRIPTION"))
        .unwrap_or_default();
    let status = match edit.public {
        Some(public) => u64::from(playlist_status(public)),
        None => current
            .u64_of("STATUS")
            .ok_or_else(|| Error::Decode("playlist without STATUS".to_owned()))?,
    };
    Ok(json!({
        "PLAYLIST_ID": id,
        "title": title,
        "description": description,
        "status": status,
    }))
}

/// `[[id, 0], …]`, the gateway's song list form.
fn song_pairs(ids: &[Id]) -> Value {
    Value::Array(ids.iter().map(|id| json!([id, 0])).collect())
}

/// `song.getFavoriteIds` results: each id with when it was loved.
fn favorite_dates(results: &Value) -> Vec<(Id, Option<u64>)> {
    gw::list(results)
        .0
        .iter()
        .filter_map(|v| {
            let date = v.u64_of("DATE_ADD").filter(|d| *d != 0);
            Some((v.u64_of("SNG_ID")?, date))
        })
        .collect()
}

/// Items of a `deezer.pageProfile` tab: `results.TAB.<tab>.data`.
fn profile_tab<'a>(results: &'a Value, tab: &str) -> &'a [Value] {
    results
        .at(&["TAB", tab])
        .map(|b| gw::list(b).0)
        .unwrap_or_default()
}

impl Session {
    async fn profile(&self, tab: &str, limit: u32) -> Result<Value> {
        self.gw(
            "deezer.pageProfile",
            json!({ "USER_ID": self.user_id(), "tab": tab, "nb": limit }),
        )
        .await
    }

    // ---- favourites ----

    /// Ids of the favourite tracks, most recently added first.
    pub async fn favorite_track_ids(&self) -> Result<Vec<Id>> {
        Ok(self
            .favorite_track_dates()
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect())
    }

    /// Ids of the favourite tracks with when they were loved, most recently added first.
    async fn favorite_track_dates(&self) -> Result<Vec<(Id, Option<u64>)>> {
        let results = self
            .gw(
                "song.getFavoriteIds",
                json!({ "nb": 10_000, "start": 0, "checksum": null }),
            )
            .await?;
        Ok(favorite_dates(&results))
    }

    /// The favourite ("loved") tracks, most recently added first, each with when it was loved.
    pub async fn favorite_tracks(&self) -> Result<Vec<Track>> {
        let dates = self.favorite_track_dates().await?;
        let ids: Vec<Id> = dates.iter().map(|(id, _)| *id).collect();
        let mut tracks = self.tracks(&ids).await?;
        let dates: HashMap<Id, u64> = dates
            .into_iter()
            .filter_map(|(id, date)| Some((id, date?)))
            .collect();
        for t in &mut tracks {
            t.added_at = t.added_at.or_else(|| dates.get(&t.id).copied());
        }
        Ok(tracks)
    }

    pub async fn favorite_albums(&self) -> Result<Vec<Album>> {
        let results = self.profile("albums", 2_000).await?;
        Ok(profile_tab(&results, "albums")
            .iter()
            .filter_map(gw::album)
            .collect())
    }

    pub async fn favorite_artists(&self) -> Result<Vec<Artist>> {
        let results = self.profile("artists", 2_000).await?;
        Ok(profile_tab(&results, "artists")
            .iter()
            .filter_map(gw::artist)
            .collect())
    }

    /// The user's own playlists and the ones they follow (loved tracks included).
    pub async fn favorite_playlists(&self) -> Result<Vec<Playlist>> {
        let results = self.profile("playlists", 2_000).await?;
        let mut list: Vec<Playlist> = profile_tab(&results, "playlists")
            .iter()
            .filter_map(gw::playlist)
            .collect();
        list.iter_mut().for_each(|p| self.fit_playlist(p));
        Ok(list)
    }

    /// Followed podcasts. Uses the profile page, then the public API's list.
    pub async fn favorite_podcasts(&self) -> Result<Vec<Podcast>> {
        match self.profile("podcasts", 2_000).await {
            Ok(results) => {
                let list = profile_tab(&results, "podcasts");
                if !list.is_empty() || results.at(&["TAB", "podcasts"]).is_some() {
                    return Ok(list.iter().filter_map(gw::podcast).collect());
                }
            }
            Err(e) if e.is_auth() => return Err(e),
            Err(e) => tracing::debug!(error = %e, "profile podcasts tab failed"),
        }
        let v = self
            .api(
                &format!("user/{}/podcasts", self.user_id()),
                &[("limit", "2000".to_owned())],
            )
            .await?;
        Ok(api::list(&v).0.iter().filter_map(api::podcast).collect())
    }

    pub async fn add_favorite(&self, what: Favorite) -> Result<()> {
        let (method, params) = what.add_call();
        self.gw(method, params).await.map(drop)
    }

    pub async fn remove_favorite(&self, what: Favorite) -> Result<()> {
        let (method, params) = what.remove_call();
        self.gw(method, params).await.map(drop)
    }

    // ---- history ----

    /// Recently played tracks, most recent first.
    pub async fn history(&self) -> Result<Vec<Track>> {
        let list = match self
            .gw("user.getSongsHistory", json!({ "start": 0, "nb": 100 }))
            .await
        {
            Ok(results) => gw::tracks(gw::list(&results).0),
            Err(e) if e.is_auth() => return Err(e),
            Err(e) => {
                tracing::debug!(error = %e, "user.getSongsHistory failed, trying the profile tab");
                let results = self.profile("history", 100).await?;
                gw::tracks(profile_tab(&results, "history"))
            }
        };
        let mut list = list;
        self.fit_tracks(&mut list);
        Ok(list)
    }

    /// Tell Deezer a track was played, so the history and Flow learn from it. Call it once the
    /// track has played for a while (Deezer counts a stream after 30 s).
    pub async fn log_listen(&self, track: &Track, quality: AudioQuality) -> Result<()> {
        // In seconds, like every other timestamp of the gateway.
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        self.gw(
            "log.listen",
            json!({
                "params": {
                    "timestamp": now,
                    "ts_listen": now,
                    "type": 1,
                    "stat": { "seek": 0, "pause": 0, "sync": 1 },
                    "media": {
                        "id": track.id.to_string(),
                        "type": "song",
                        "format": quality.api_format(),
                    },
                }
            }),
        )
        .await
        .map(drop)
    }

    // ---- own playlists ----

    /// Create a playlist; returns its id.
    pub async fn create_playlist(
        &self,
        title: &str,
        description: Option<&str>,
        public: bool,
        tracks: &[Id],
    ) -> Result<Id> {
        let results = self
            .gw(
                "playlist.create",
                json!({
                    "title": title,
                    "description": description.unwrap_or_default(),
                    "status": playlist_status(public),
                    "songs": song_pairs(tracks),
                }),
            )
            .await?;
        crate::json::as_u64(&results)
            .or_else(|| results.u64_of("PLAYLIST_ID"))
            .ok_or_else(|| Error::Decode("playlist.create did not return an id".to_owned()))
    }

    /// Change a playlist's title, description or visibility; the rest is kept.
    pub async fn update_playlist(&self, id: Id, edit: &PlaylistEdit) -> Result<()> {
        let current = self
            .gw(
                "deezer.pagePlaylist",
                json!({
                    "PLAYLIST_ID": id,
                    "lang": self.language(),
                    "nb": 1,
                    "start": 0,
                    "header": true,
                }),
            )
            .await?;
        let current = current.field("DATA").ok_or(Error::NotFound)?;
        self.gw("playlist.update", update_params(id, edit, current)?)
            .await
            .map(drop)
    }

    pub async fn rename_playlist(&self, id: Id, title: &str) -> Result<()> {
        let edit = PlaylistEdit {
            title: Some(title.to_owned()),
            ..Default::default()
        };
        self.update_playlist(id, &edit).await
    }

    pub async fn delete_playlist(&self, id: Id) -> Result<()> {
        self.gw("playlist.delete", json!({ "PLAYLIST_ID": id }))
            .await
            .map(drop)
    }

    /// Append tracks to a playlist.
    pub async fn add_to_playlist(&self, id: Id, tracks: &[Id]) -> Result<()> {
        self.gw(
            "playlist.addSongs",
            json!({ "PLAYLIST_ID": id, "songs": song_pairs(tracks), "offset": -1 }),
        )
        .await
        .map(drop)
    }

    pub async fn remove_from_playlist(&self, id: Id, tracks: &[Id]) -> Result<()> {
        self.gw(
            "playlist.deleteSongs",
            json!({ "PLAYLIST_ID": id, "songs": song_pairs(tracks) }),
        )
        .await
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixture;

    #[test]
    fn favorite_calls() {
        let (m, p) = Favorite::Playlist(5).add_call();
        assert_eq!(m, "playlist.addFavorite");
        assert_eq!(p, json!({"PARENT_PLAYLIST_ID": 5}));
        let (m, p) = Favorite::Playlist(5).remove_call();
        assert_eq!(m, "playlist.deleteFavorite");
        assert_eq!(p, json!({"PLAYLIST_ID": 5}));
        assert_eq!(Favorite::Track(1).add_call().0, "favorite_song.add");
        assert_eq!(Favorite::Album(1).remove_call().0, "album.deleteFavorite");
        assert_eq!(Favorite::Artist(1).add_call().0, "artist.addFavorite");
    }

    #[test]
    fn songs_and_status() {
        assert_eq!(song_pairs(&[1, 2]), json!([[1, 0], [2, 0]]));
        assert_eq!(playlist_status(true), 0);
        assert_eq!(playlist_status(false), 1);
    }

    #[test]
    fn partial_updates_keep_the_rest() {
        let current = json!({"TITLE": "Old", "DESCRIPTION": "About", "STATUS": "1"});
        let rename = PlaylistEdit {
            title: Some("New".into()),
            ..Default::default()
        };
        assert_eq!(
            update_params(5, &rename, &current).unwrap(),
            json!({"PLAYLIST_ID": 5, "title": "New", "description": "About", "status": 1}),
            "still private"
        );
        let publish = PlaylistEdit {
            public: Some(true),
            description: Some(String::new()),
            ..Default::default()
        };
        assert_eq!(
            update_params(5, &publish, &current).unwrap(),
            json!({"PLAYLIST_ID": 5, "title": "Old", "description": "", "status": 0})
        );
        // Never guess the visibility.
        assert!(update_params(5, &rename, &json!({"TITLE": "Old"})).is_err());
    }

    #[test]
    fn profile_tabs() {
        let v = fixture("gw_page_profile_albums.json");
        let albums: Vec<Album> = profile_tab(&v["results"], "albums")
            .iter()
            .filter_map(gw::album)
            .collect();
        assert_eq!(albums.len(), 2);
        assert_eq!(albums[0].title, "Discovery");
        assert!(profile_tab(&v["results"], "artists").is_empty());
    }

    #[test]
    fn favorite_ids() {
        let v = fixture("gw_favorite_ids.json");
        let ids: Vec<Id> = gw::list(&v["results"])
            .0
            .iter()
            .filter_map(|v| v.u64_of("SNG_ID"))
            .collect();
        assert_eq!(ids, [3_135_556, 3_135_553]);
    }

    #[test]
    fn favourites_say_when_they_were_loved() {
        let v = fixture("gw_favorite_ids.json");
        assert_eq!(
            favorite_dates(&v["results"]),
            [
                (3_135_556, Some(1_765_000_000)),
                (3_135_553, Some(1_764_000_000))
            ]
        );
    }
}
