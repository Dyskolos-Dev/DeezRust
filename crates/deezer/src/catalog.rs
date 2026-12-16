//! Catalogue: pages, search, tracks, albums, artists, playlists, podcasts, mixes.

use dz_core::{
    Album, Artist, ArtistRef, Episode, Id, Item, Mix, Playlist, Podcast, SearchResults, Section,
    Track,
};
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::json::JsonExt;
use crate::map::{api, gw, page};
use crate::mix::{artist_mix, flow_mix, MixKind};
use crate::Session;

/// One page of a paginated list.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Offset of the first item.
    pub start: u32,
    /// Total number of items, when Deezer says.
    pub total: Option<u32>,
    next: Option<u32>,
}

impl<T> Page<T> {
    /// `items` are those mapped from `list`, the gateway's `{data, total, next?}` block.
    fn new(items: Vec<T>, start: u32, list: &Value) -> Self {
        let (data, total) = gw::list(list);
        Page {
            items,
            start,
            total,
            next: next_offset(start, data.len() as u32, list.u32_of("next"), total),
        }
    }

    /// Offset of the next page, `None` at the end. Use it rather than `start + items.len()`:
    /// entries that cannot be shown (an episode in a playlist…) count in Deezer's offsets but
    /// are not in `items`, which can even be empty in the middle of a list.
    pub fn next_start(&self) -> Option<u32> {
        self.next
    }
}

/// Where the page after `raw` entries from `start` begins. Deezer's own `next` wins when it is
/// further: it also counts the entries the gateway filtered out.
fn next_offset(start: u32, raw: u32, next: Option<u32>, total: Option<u32>) -> Option<u32> {
    if raw == 0 {
        return None;
    }
    let next = start.saturating_add(raw).max(next.unwrap_or(0));
    match total {
        Some(total) if next >= total => None,
        _ => Some(next),
    }
}

/// What to search for in [`Session::search_page`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchKind {
    Track,
    Album,
    Artist,
    Playlist,
    Podcast,
}

impl SearchKind {
    fn output(self) -> &'static str {
        match self {
            SearchKind::Track => "TRACK",
            SearchKind::Album => "ALBUM",
            SearchKind::Artist => "ARTIST",
            SearchKind::Playlist => "PLAYLIST",
            SearchKind::Podcast => "SHOW",
        }
    }
}

/// Batch size for `song.getListData`.
const LIST_BATCH: usize = 200;
/// `ROLE_ID` of an album's main artist (others: featured, remixer…).
const MAIN_ARTIST_ROLE: u32 = 0;
/// The page of Deezer's new releases.
const NEW_RELEASES_PAGE: &str = "channels/new";

impl Session {
    // ---- pages ----

    /// The personalised home page (Flow, "Made for you", recently played…). Falls back to the
    /// public charts when the gateway page is unavailable.
    pub async fn home(&self) -> Result<Vec<Section>> {
        self.page_or_charts("home").await
    }

    /// The Explore page (genres, moods, new releases…), charts as a fallback.
    pub async fn explore(&self) -> Result<Vec<Section>> {
        self.page_or_charts("channels/explore").await
    }

    /// Any gateway page by its target, e.g. the `channels/rock` of a [`MixKind::Page`] tile.
    pub async fn page(&self, target: &str) -> Result<Vec<Section>> {
        let input = page::gateway_input(target.trim_start_matches('/'), self.language());
        let results = self
            .gw_with_input("page.get", json!({}), Some(&input))
            .await?;
        let mut sections = page::sections(&results);
        self.fit_sections(&mut sections);
        Ok(sections)
    }

    async fn page_or_charts(&self, target: &str) -> Result<Vec<Section>> {
        match self.page(target).await {
            Ok(sections) if !sections.is_empty() => Ok(sections),
            Ok(_) => self.charts().await,
            Err(e) if e.is_auth() => Err(e),
            Err(e) => {
                tracing::warn!(target, error = %e, "page.get failed, showing the charts instead");
                self.charts().await
            }
        }
    }

    /// The public charts of the account's country: top tracks, albums, artists, playlists,
    /// podcasts.
    pub async fn charts(&self) -> Result<Vec<Section>> {
        let v = self.api("chart/0", &[("limit", "25".to_owned())]).await?;
        let mut sections = api::chart_sections(&v);
        self.fit_sections(&mut sections);
        Ok(sections)
    }

    // ---- search ----

    /// Search everything at once: best match and the first results of each kind.
    pub async fn search(&self, query: &str) -> Result<SearchResults> {
        let results = self
            .gw(
                "deezer.pageSearch",
                json!({
                    "query": query,
                    "start": 0,
                    "nb": 25,
                    "suggest": true,
                    "artist_suggest": true,
                    "top_tracks": true,
                }),
            )
            .await?;
        let mut s = gw::search(&results);
        self.fit_tracks(&mut s.tracks);
        if let Some(top) = &mut s.top {
            self.fit_item(top);
        }
        for p in &mut s.playlists {
            self.fit_playlist(p);
        }
        Ok(s)
    }

    async fn search_page(
        &self,
        query: &str,
        kind: SearchKind,
        start: u32,
        limit: u32,
    ) -> Result<Value> {
        self.gw(
            "search.music",
            json!({
                "query": query,
                "filter": "ALL",
                "output": kind.output(),
                "start": start,
                "nb": limit,
            }),
        )
        .await
    }

    pub async fn search_tracks(&self, query: &str, start: u32, limit: u32) -> Result<Page<Track>> {
        let results = self
            .search_page(query, SearchKind::Track, start, limit)
            .await?;
        let items = self.track_list(&results)?;
        Ok(Page::new(items, start, &results))
    }

    pub async fn search_albums(&self, query: &str, start: u32, limit: u32) -> Result<Page<Album>> {
        let results = self
            .search_page(query, SearchKind::Album, start, limit)
            .await?;
        Ok(Page::new(
            gw::map_list(&results, gw::album),
            start,
            &results,
        ))
    }

    pub async fn search_artists(
        &self,
        query: &str,
        start: u32,
        limit: u32,
    ) -> Result<Page<Artist>> {
        let results = self
            .search_page(query, SearchKind::Artist, start, limit)
            .await?;
        Ok(Page::new(
            gw::map_list(&results, gw::artist),
            start,
            &results,
        ))
    }

    pub async fn search_playlists(
        &self,
        query: &str,
        start: u32,
        limit: u32,
    ) -> Result<Page<Playlist>> {
        let results = self
            .search_page(query, SearchKind::Playlist, start, limit)
            .await?;
        let mut items = gw::map_list(&results, gw::playlist);
        items.iter_mut().for_each(|p| self.fit_playlist(p));
        Ok(Page::new(items, start, &results))
    }

    pub async fn search_podcasts(
        &self,
        query: &str,
        start: u32,
        limit: u32,
    ) -> Result<Page<Podcast>> {
        let results = self
            .search_page(query, SearchKind::Podcast, start, limit)
            .await?;
        Ok(Page::new(
            gw::map_list(&results, gw::podcast),
            start,
            &results,
        ))
    }

    // ---- tracks ----

    /// One track with its private data (track token, formats, gain).
    pub async fn track(&self, id: Id) -> Result<Track> {
        let results = self.gw("song.getData", json!({ "SNG_ID": id })).await?;
        let mut t = gw::track(&results).ok_or(Error::NotFound)?;
        self.fit_track(&mut t);
        Ok(t)
    }

    /// Several tracks with their private data, in the order asked (unknown ids are left out).
    pub async fn tracks(&self, ids: &[Id]) -> Result<Vec<Track>> {
        let mut out = Vec::with_capacity(ids.len());
        for batch in ids.chunks(LIST_BATCH) {
            let results = self
                .gw("song.getListData", json!({ "SNG_IDS": batch }))
                .await?;
            out.extend(gw::tracks(gw::list(&results).0));
        }
        self.fit_tracks(&mut out);
        Ok(out)
    }

    // ---- albums ----

    /// An album with all its tracks.
    pub async fn album(&self, id: Id) -> Result<Album> {
        let results = self
            .gw(
                "deezer.pageAlbum",
                json!({ "ALB_ID": id, "lang": self.language(), "header": true, "tab": 0 }),
            )
            .await?;
        let mut a = gw::album_page(&results).ok_or(Error::NotFound)?;
        self.fit_tracks(&mut a.tracks);
        Ok(a)
    }

    // ---- artists ----

    /// An artist with top tracks, the first albums and related artists.
    pub async fn artist(&self, id: Id) -> Result<Artist> {
        let results = self
            .gw(
                "deezer.pageArtist",
                json!({ "ART_ID": id, "lang": self.language(), "header": true, "tab": 0 }),
            )
            .await?;
        let mut a = gw::artist_page(&results).ok_or(Error::NotFound)?;
        self.fit_tracks(&mut a.top_tracks);
        Ok(a)
    }

    pub async fn artist_top_tracks(&self, id: Id, limit: u32) -> Result<Vec<Track>> {
        let results = self
            .gw("artist.getTopTrack", json!({ "ART_ID": id, "nb": limit }))
            .await?;
        self.track_list(&results)
    }

    /// The artist's own releases (albums, singles, EPs, compilations), as Deezer orders them.
    /// Compilations, covers and other artists' releases they appear on are left out.
    pub async fn artist_discography(&self, id: Id, start: u32, limit: u32) -> Result<Page<Album>> {
        let results = self
            .gw(
                "album.getDiscography",
                json!({
                    "ART_ID": id,
                    "discography_mode": "all",
                    "filter_role_id": [MAIN_ARTIST_ROLE],
                    "nb": limit,
                    "nb_songs": 0,
                    "start": start,
                }),
            )
            .await?;
        Ok(Page::new(
            gw::map_list(&results, gw::album),
            start,
            &results,
        ))
    }

    /// Artists similar to this one.
    pub async fn artist_related(&self, id: Id) -> Result<Vec<ArtistRef>> {
        let v = self
            .api(
                &format!("artist/{id}/related"),
                &[("limit", "50".to_owned())],
            )
            .await?;
        Ok(api::list(&v).0.iter().filter_map(api::artist_ref).collect())
    }

    // ---- playlists ----

    /// A playlist with its first 100 tracks; get the rest with [`Session::playlist_tracks`].
    pub async fn playlist(&self, id: Id) -> Result<Playlist> {
        Ok(self.playlist_head(id).await?.0)
    }

    /// The playlist with its first tracks, and where the next ones start.
    async fn playlist_head(&self, id: Id) -> Result<(Playlist, Option<u32>)> {
        let results = self
            .gw(
                "deezer.pagePlaylist",
                json!({
                    "PLAYLIST_ID": id,
                    "lang": self.language(),
                    "nb": 100,
                    "start": 0,
                    "tags": true,
                    "header": true,
                }),
            )
            .await?;
        let mut p = gw::playlist_page(&results).ok_or(Error::NotFound)?;
        self.fit_playlist(&mut p);
        let songs = results.field("SONGS").unwrap_or(&Value::Null);
        let next = Page::<Track>::new(Vec::new(), 0, songs).next_start();
        Ok((p, next))
    }

    /// A page of a playlist's tracks.
    pub async fn playlist_tracks(&self, id: Id, start: u32, limit: u32) -> Result<Page<Track>> {
        let results = self
            .gw(
                "playlist.getSongs",
                json!({ "PLAYLIST_ID": id, "start": start, "nb": limit }),
            )
            .await?;
        let items = self.track_list(&results)?;
        Ok(Page::new(items, start, &results))
    }

    /// A playlist with every track (one more request per 500 tracks after the first 100).
    pub async fn playlist_full(&self, id: Id) -> Result<Playlist> {
        let (mut p, mut next) = self.playlist_head(id).await?;
        while let Some(start) = next {
            let page = self.playlist_tracks(id, start, 500).await?;
            next = page.next_start();
            p.tracks.extend(page.items);
        }
        Ok(p)
    }

    // ---- podcasts ----

    /// A podcast with its latest 50 episodes; more with [`Session::podcast_episodes`].
    pub async fn podcast(&self, id: Id) -> Result<Podcast> {
        let results = self.show_page(id, 0, 50).await?;
        gw::show_page(&results).ok_or(Error::NotFound)
    }

    pub async fn podcast_episodes(&self, id: Id, start: u32, limit: u32) -> Result<Page<Episode>> {
        let results = self.show_page(id, start, limit).await?;
        let episodes = results.field("EPISODES").unwrap_or(&Value::Null);
        Ok(Page::new(
            gw::map_list(episodes, gw::episode),
            start,
            episodes,
        ))
    }

    async fn show_page(&self, id: Id, start: u32, limit: u32) -> Result<Value> {
        self.gw(
            "deezer.pageShow",
            json!({
                "SHOW_ID": id,
                "country": self.country().unwrap_or_default(),
                "lang": self.language(),
                "nb": limit,
                "start": start,
                "user_id": self.user_id(),
            }),
        )
        .await
    }

    // ---- mixes ----

    /// The next tracks of a mix (Flow, artist / track mix, radio, smart track list). Call again
    /// for more: Deezer returns a new batch each time.
    pub async fn mix_tracks(&self, mix: &Mix) -> Result<Vec<Track>> {
        match MixKind::parse(&mix.id) {
            Some(MixKind::Flow { config }) => self.flow(config.as_deref()).await,
            Some(MixKind::SmartTracklist(id)) => self.smart_tracklist(&id).await,
            Some(MixKind::Radio(id)) => self.radio_tracks(id).await,
            Some(MixKind::Artist(id)) => self.artist_mix(id).await,
            Some(MixKind::Track(id)) => self.track_mix(id).await,
            Some(MixKind::Page(target)) => Err(Error::NotAvailable(format!(
                "'{target}' is a page, open it with Session::page"
            ))),
            None => Err(Error::NotFound),
        }
    }

    /// The user's Flow, or a Flow mood / genre with its config id.
    pub async fn flow(&self, config: Option<&str>) -> Result<Vec<Track>> {
        let mut params = json!({ "user_id": self.user_id() });
        if let Some(config) = config {
            params["config_id"] = json!(config);
        }
        let results = self.gw("radio.getUserRadio", params).await?;
        self.track_list(&results)
    }

    /// Tracks like this one, starting with it.
    pub async fn track_mix(&self, track_id: Id) -> Result<Vec<Track>> {
        let results = self
            .gw(
                "song.getSearchTrackMix",
                json!({ "sng_id": track_id, "start_with_input_track": "true" }),
            )
            .await?;
        self.track_list(&results)
    }

    /// Tracks by this artist and similar ones. Falls back to the public artist radio.
    pub async fn artist_mix(&self, artist_id: Id) -> Result<Vec<Track>> {
        match self
            .gw("smart.getSmartRadio", json!({ "art_id": artist_id }))
            .await
        {
            Ok(results) => self.track_list(&results),
            Err(e) if e.is_auth() => Err(e),
            Err(e) => {
                tracing::debug!(error = %e, "smart radio failed, using the public artist radio");
                let v = self.api(&format!("artist/{artist_id}/radio"), &[]).await?;
                self.public_tracks_with_tokens(api::list(&v).0).await
            }
        }
    }

    /// A Deezer radio (genre / mood mix).
    pub async fn radio_tracks(&self, radio_id: Id) -> Result<Vec<Track>> {
        let v = self
            .api(
                &format!("radio/{radio_id}/tracks"),
                &[("limit", "40".to_owned())],
            )
            .await?;
        self.public_tracks_with_tokens(api::list(&v).0).await
    }

    /// A smart track list (daily mixes, "discover"…).
    pub async fn smart_tracklist(&self, id: &str) -> Result<Vec<Track>> {
        let results = self
            .gw(
                "deezer.pageSmartTracklist",
                json!({ "smarttracklist_id": id }),
            )
            .await?;
        let songs = results.field("SONGS").unwrap_or(&results);
        self.track_list(songs)
    }

    fn track_list(&self, results: &Value) -> Result<Vec<Track>> {
        let mut t = gw::tracks(gw::list(results).0);
        self.fit_tracks(&mut t);
        Ok(t)
    }

    /// Public tracks lack the private data needed to play them: fetch it in one batch.
    async fn public_tracks_with_tokens(&self, list: &[Value]) -> Result<Vec<Track>> {
        let ids: Vec<Id> = api::tracks(list).iter().map(|t| t.id).collect();
        self.tracks(&ids).await
    }

    /// Recommendations built from the account: Flow, mixes of the favourite artists, and the new
    /// releases Deezer shows this account.
    pub async fn recommendations(&self) -> Result<Vec<Section>> {
        let mut sections = vec![Section {
            title: "Flow".to_owned(),
            subtitle: Some("Your endless personal mix".to_owned()),
            items: vec![Item::Mix(flow_mix())],
        }];
        match self.favorite_artists().await {
            Ok(artists) => {
                let mixes: Vec<Item> = artists
                    .iter()
                    .take(12)
                    .map(|a| Item::Mix(artist_mix(a.id, &a.name, a.picture.clone())))
                    .collect();
                if !mixes.is_empty() {
                    sections.push(Section {
                        title: "Mixes of your favourite artists".to_owned(),
                        subtitle: None,
                        items: mixes,
                    });
                }
            }
            Err(e) if e.is_auth() => return Err(e),
            Err(e) => tracing::debug!(error = %e, "no favourite artists for recommendations"),
        }
        match self.page(NEW_RELEASES_PAGE).await {
            Ok(page) => {
                let items = albums_of(page, 25);
                if !items.is_empty() {
                    sections.push(Section {
                        title: "New releases".to_owned(),
                        subtitle: None,
                        items,
                    });
                }
            }
            Err(e) if e.is_auth() => return Err(e),
            Err(e) => tracing::debug!(error = %e, "no new releases page"),
        }
        Ok(sections)
    }
}

/// The first `max` distinct albums of a page.
fn albums_of(sections: Vec<Section>, max: usize) -> Vec<Item> {
    let mut seen = std::collections::HashSet::new();
    sections
        .into_iter()
        .flat_map(|s| s.items)
        .filter(|item| matches!(item, Item::Album(a) if seen.insert(a.id)))
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_next_start() {
        let next = |start, list: Value| Page::<u8>::new(vec![], start, &list).next_start();
        assert_eq!(next(0, json!({"data": [1, 2, 3], "total": 5})), Some(3));
        assert_eq!(next(3, json!({"data": [4, 5], "total": 5})), None);
        assert_eq!(next(10, json!({"data": [1]})), Some(11));
        assert_eq!(next(10, json!({"data": [], "total": 50})), None);
        assert_eq!(next(0, Value::Null), None);
        // The gateway filtered an entry out of the page: its `next` counts it.
        assert_eq!(
            next(0, json!({"data": [1, 2], "total": 9, "next": 3})),
            Some(3)
        );
        assert_eq!(next(0, json!({"data": [1], "total": 1, "next": 20})), None);
    }

    #[test]
    fn skipped_entries_count_in_the_next_offset() {
        // The fixture's three entries hold an episode, which is not a track.
        let v = crate::map::fixture("gw_page_playlist.json");
        let songs = &v["results"]["SONGS"];
        let raw = songs["data"].as_array().unwrap().len() as u32;
        let page = Page::new(gw::map_list(songs, gw::track), 0, songs);
        assert!((page.items.len() as u32) < raw);
        assert_eq!(page.next_start(), Some(raw));
    }

    #[test]
    fn albums_of_a_page_are_distinct() {
        let album = |id| {
            Item::Album(Album {
                id,
                ..Default::default()
            })
        };
        let section = |items| Section {
            items,
            ..Default::default()
        };
        let got = albums_of(
            vec![
                section(vec![Item::Mix(flow_mix()), album(1)]),
                section(vec![album(2), album(1), album(3)]),
            ],
            2,
        );
        assert_eq!(got, [album(1), album(2)]);
    }

    #[test]
    fn search_outputs() {
        assert_eq!(SearchKind::Podcast.output(), "SHOW");
        assert_eq!(SearchKind::Track.output(), "TRACK");
    }
}
