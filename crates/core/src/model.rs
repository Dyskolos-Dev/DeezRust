//! Deezer domain model, independent of the wire format (dz-deezer maps API JSON into these).
use serde::{Deserialize, Serialize};

/// Deezer numeric ids are strings on the private API and numbers on the public one: keep them as u64.
pub type Id = u64;

/// A picture on Deezer's CDN: `md5` + `kind` build any size, see [`Picture::url`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Picture {
    pub md5: String,
    /// "cover", "artist", "playlist", "user", "talk" (podcasts), "misc".
    pub kind: String,
}

impl Picture {
    pub fn url(&self, size: u32) -> Option<String> {
        if self.md5.is_empty() {
            return None;
        }
        Some(format!(
            "https://e-cdns-images.dzcdn.net/images/{}/{}/{size}x{size}-000000-80-0-0.jpg",
            self.kind, self.md5
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AudioQuality {
    /// MP3 128 kbps (free accounts).
    Mp3_128,
    /// MP3 320 kbps (Premium).
    #[default]
    Mp3_320,
    /// FLAC 16-bit/44.1 kHz (Premium / HiFi).
    Flac,
}

impl AudioQuality {
    /// The format name Deezer's media API expects.
    pub fn api_format(self) -> &'static str {
        match self {
            AudioQuality::Mp3_128 => "MP3_128",
            AudioQuality::Mp3_320 => "MP3_320",
            AudioQuality::Flac => "FLAC",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ArtistRef {
    pub id: Id,
    pub name: String,
    pub picture: Picture,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AlbumRef {
    pub id: Id,
    pub title: String,
    pub cover: Picture,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Track {
    pub id: Id,
    pub title: String,
    pub version: Option<String>,
    pub artists: Vec<ArtistRef>,
    pub album: AlbumRef,
    pub duration_secs: u32,
    pub track_number: Option<u32>,
    pub disk_number: Option<u32>,
    pub explicit: bool,
    pub isrc: Option<String>,
    /// Loudness gain in dB from Deezer (used for volume normalization), if known.
    pub gain_db: Option<f32>,
    /// Private-API token needed to request the media URL.
    pub track_token: Option<String>,
    /// Formats the current account may stream for this track.
    pub available_qualities: Vec<AudioQuality>,
    pub readable: bool,
    pub has_lyrics: bool,
    /// When it was added to the playlist it is shown in (or loved, for the favourites), as unix
    /// seconds; `None` where Deezer does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<u64>,
}

impl Track {
    pub fn artist_names(&self) -> String {
        self.artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Album {
    pub id: Id,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub cover: Picture,
    pub release_date: Option<String>,
    pub record_type: Option<String>,
    pub label: Option<String>,
    pub fans: Option<u64>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Artist {
    pub id: Id,
    pub name: String,
    pub picture: Picture,
    pub fans: Option<u64>,
    pub bio: Option<String>,
    pub top_tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub related: Vec<ArtistRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Playlist {
    pub id: Id,
    pub title: String,
    pub description: Option<String>,
    pub picture: Picture,
    pub creator: Option<UserRef>,
    pub track_count: u32,
    pub duration_secs: u32,
    pub is_public: bool,
    pub is_collaborative: bool,
    pub is_loved_tracks: bool,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct UserRef {
    pub id: Id,
    pub name: String,
    pub picture: Picture,
}

/// The signed-in account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct User {
    pub id: Id,
    pub name: String,
    pub picture: Picture,
    pub country: Option<String>,
    pub offer_name: Option<String>,
    /// Best quality the subscription allows.
    pub max_quality: AudioQuality,
    pub loved_tracks_playlist: Option<Id>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Podcast {
    pub id: Id,
    pub title: String,
    pub description: Option<String>,
    pub picture: Picture,
    pub episodes: Vec<Episode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Episode {
    pub id: Id,
    pub title: String,
    pub description: Option<String>,
    pub podcast_id: Id,
    pub picture: Picture,
    pub duration_secs: u32,
    pub release_date: Option<String>,
    /// Direct (unencrypted) stream URL when Deezer gives one.
    pub stream_url: Option<String>,
}

/// A Flow / mix / radio that yields an endless stream of tracks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Mix {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub picture: Picture,
}

/// Anything a page or search result can show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Item {
    Track(Track),
    Album(Album),
    Artist(Artist),
    Playlist(Playlist),
    Podcast(Podcast),
    Episode(Episode),
    Mix(Mix),
}

/// One row of the home / explore pages ("Made for you", "Recently played"…).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Section {
    pub title: String,
    pub subtitle: Option<String>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SearchResults {
    pub top: Option<Item>,
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
    pub podcasts: Vec<Podcast>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    /// Start of the line, in milliseconds.
    pub start_ms: u64,
    pub duration_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Lyrics {
    /// Empty when only unsynced text exists.
    pub synced: Vec<LyricLine>,
    pub plain: Option<String>,
    pub copyright: Option<String>,
}
