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
}

impl<T> Page<T> {
    fn new(items: Vec<T>, start: u32, total: Option<u32>) -> Self {
        Page {
            items,
            start,
            total,
        }
    }

    /// Offset of the next page, `None` at the end.
    pub fn next_start(&self) -> Option<u32> {
        if self.items.is_empty() {
            return None;
        }
        let next = self.start + self.items.len() as u32;
        match self.total {
            Some(total) if next >= total => None,
            _ => Some(next),
        }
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
    ) -> Result<(Vec<Value>, Option<u32>)> {
        let results = self
            .gw(
                "search.music",
                json!({
                    "query": query,
                    "filter": "ALL",
                    "output": kind.output(),
                    "start": start,
                    "nb": limit,
                }),
            )
            .await?;
        let (data, total) = gw::list(&results);
        Ok((data.to_vec(), total))
    }

    pub async fn search_tracks(&self, query: &str, start: u32, limit: u32) -> Result<Page<Track>> {
        let (data, total) = self
            .search_page(query, SearchKind::Track, start, limit)
            .await?;
        let mut items = gw::tracks(&data);
        self.fit_tracks(&mut items);
        Ok(Page::new(items, start, total))
    }

    pub async fn search_albums(&self, query: &str, start: u32, limit: u32) -> Result<Page<Album>> {
        let (data, total) = self
            .search_page(query, SearchKind::Album, start, limit)
            .await?;
        Ok(Page::new(
            data.iter().filter_map(gw::album).collect(),
            start,
            total,
        ))
    }

    pub async fn search_artists(
        &self,
        query: &str,
        start: u32,
        limit: u32,
    ) -> Result<Page<Artist>> {
        let (data, total) = self
            .search_page(query, SearchKind::Artist, start, limit)
            .await?;
        Ok(Page::new(
            data.iter().filter_map(gw::artist).collect(),
            start,
            total,
        ))
    }

    pub async fn search_playlists(
        &self,
        query: &str,
        start: u32,
        limit: u32,
    ) -> Result<Page<Playlist>> {
        let (data, total) = self
            .search_page(query, SearchKind::Playlist, start, limit)
            .await?;
        let mut items: Vec<Playlist> = data.iter().filter_map(gw::playlist).collect();
        items.iter_mut().for_each(|p| self.fit_playlist(p));
        Ok(Page::new(items, start, total))
    }

    pub async fn search_podcasts(
        &self,
        query: &str,
        start: u32,
        limit: u32,
    ) -> Result<Page<Podcast>> {
        let (data, total) = self
            .search_page(query, SearchKind::Podcast, start, limit)
            .await?;
        Ok(Page::new(
            data.iter().filter_map(gw::podcast).collect(),
            start,
            total,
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
        let mut t = gw::tracks(gw::list(&results).0);
        self.fit_tracks(&mut t);
        Ok(t)
    }

    /// The artist's releases (albums, singles, EPs, compilations), newest first.
    pub async fn artist_discography(&self, id: Id, start: u32, limit: u32) -> Result<Page<Album>> {
        let results = self
            .gw(
                "album.getDiscography",
                json!({
                    "ART_ID": id,
                    "discography_mode": "all",
                    "nb": limit,
                    "nb_songs": 0,
                    "start": start,
                }),
            )
            .await?;
        let (data, total) = gw::list(&results);
        Ok(Page::new(
            data.iter().filter_map(gw::album).collect(),
            start,
            total,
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
        let (mut p, _) = gw::playlist_page(&results).ok_or(Error::NotFound)?;
        self.fit_playlist(&mut p);
        Ok(p)
    }

    /// A page of a playlist's tracks.
    pub async fn playlist_tracks(&self, id: Id, start: u32, limit: u32) -> Result<Page<Track>> {
        let (items, _, total) = self.playlist_songs(id, start, limit).await?;
        Ok(Page::new(items, start, total))
    }

    /// Tracks, number of raw entries (episodes included) and total, from `start`.
    async fn playlist_songs(
        &self,
        id: Id,
        start: u32,
        limit: u32,
    ) -> Result<(Vec<Track>, u32, Option<u32>)> {
        let results = self
            .gw(
                "playlist.getSongs",
                json!({ "PLAYLIST_ID": id, "start": start, "nb": limit }),
            )
            .await?;
        let (data, total) = gw::list(&results);
        let mut items = gw::tracks(data);
        self.fit_tracks(&mut items);
        Ok((items, data.len() as u32, total))
    }

    /// A playlist with every track (one more request per 500 tracks after the first 100).
    pub async fn playlist_full(&self, id: Id) -> Result<Playlist> {
        let mut p = self.playlist(id).await?;
        let mut start = 100;
        while start < p.track_count {
            let (items, raw, _) = self.playlist_songs(id, start, 500).await?;
            if raw == 0 {
                break;
            }
            p.tracks.extend(items);
            start += raw;
        }
        Ok(p)
    }

    // ---- podcasts ----

    /// A podcast with its latest 50 episodes; more with [`Session::podcast_episodes`].
    pub async fn podcast(&self, id: Id) -> Result<Podcast> {
        let (p, _) = self.show_page(id, 0, 50).await?;
        Ok(p)
    }

    pub async fn podcast_episodes(&self, id: Id, start: u32, limit: u32) -> Result<Page<Episode>> {
        let (p, total) = self.show_page(id, start, limit).await?;
        Ok(Page::new(p.episodes, start, total))
    }

    async fn show_page(&self, id: Id, start: u32, limit: u32) -> Result<(Podcast, Option<u32>)> {
        let results = self
            .gw(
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
            .await?;
        gw::show_page(&results).ok_or(Error::NotFound)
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

    /// Recommendations built from the account: Flow, mixes of the favourite artists, and new
    /// releases picked by Deezer's editors.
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
        match self
            .api("editorial/0/releases", &[("limit", "25".to_owned())])
            .await
        {
            Ok(v) => {
                let items: Vec<Item> = api::list(&v)
                    .0
                    .iter()
                    .filter_map(api::album)
                    .map(Item::Album)
                    .collect();
                if !items.is_empty() {
                    sections.push(Section {
                        title: "New releases".to_owned(),
                        subtitle: None,
                        items,
                    });
                }
            }
            Err(e) => tracing::debug!(error = %e, "no editorial releases"),
        }
        Ok(sections)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_next_start() {
        let p = Page::new(vec![1, 2, 3], 0, Some(5));
        assert_eq!(p.next_start(), Some(3));
        let p = Page::new(vec![4, 5], 3, Some(5));
        assert_eq!(p.next_start(), None);
        let p = Page::new(vec![1], 10, None);
        assert_eq!(p.next_start(), Some(11));
        let p: Page<u8> = Page::new(vec![], 10, None);
        assert_eq!(p.next_start(), None);
    }

    #[test]
    fn search_outputs() {
        assert_eq!(SearchKind::Podcast.output(), "SHOW");
        assert_eq!(SearchKind::Track.output(), "TRACK");
    }
}
