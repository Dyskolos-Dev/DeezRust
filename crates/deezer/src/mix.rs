//! What a [`Mix`] id stands for.
//!
//! dz-core's [`Mix`] is a playable "endless" source with a string id. dz-deezer encodes the
//! source in that id so the app can hand any mix back to [`crate::Session::mix_tracks`]:
//!
//! | id                     | source                                                    |
//! |------------------------|-----------------------------------------------------------|
//! | `flow`                 | the user's Flow                                           |
//! | `flow:<config>`        | a Flow mood / genre (`radio.getUserRadio` `config_id`)    |
//! | `smarttracklist:<id>`  | a smart track list (daily mixes, discoveries…)            |
//! | `radio:<id>`           | a Deezer radio / genre mix                                |
//! | `artist:<id>`          | an artist mix (smart radio)                               |
//! | `track:<id>`           | a track mix ("mix inspired by this track")                |
//! | `page:<target>`        | not playable: a page of sections (an Explore channel such |
//! |                        | as `channels/rock`), open it with [`crate::Session::page`] |

use dz_core::{Id, Mix, Picture};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MixKind {
    Flow {
        config: Option<String>,
    },
    SmartTracklist(String),
    Radio(Id),
    Artist(Id),
    Track(Id),
    /// A page of sections, not a list of tracks.
    Page(String),
}

impl MixKind {
    /// Parse a [`Mix::id`]; `None` for ids this crate did not make.
    pub fn parse(id: &str) -> Option<MixKind> {
        if id == "flow" {
            return Some(MixKind::Flow { config: None });
        }
        let (kind, rest) = id.split_once(':')?;
        if rest.is_empty() {
            return None;
        }
        Some(match kind {
            "flow" => MixKind::Flow {
                config: Some(rest.to_owned()),
            },
            "smarttracklist" => MixKind::SmartTracklist(rest.to_owned()),
            "radio" => MixKind::Radio(rest.parse().ok()?),
            "artist" => MixKind::Artist(rest.parse().ok()?),
            "track" => MixKind::Track(rest.parse().ok()?),
            "page" => MixKind::Page(rest.to_owned()),
            _ => return None,
        })
    }

    /// The [`Mix::id`] for this source.
    pub fn id(&self) -> String {
        match self {
            MixKind::Flow { config: None } => "flow".to_owned(),
            MixKind::Flow { config: Some(c) } => format!("flow:{c}"),
            MixKind::SmartTracklist(id) => format!("smarttracklist:{id}"),
            MixKind::Radio(id) => format!("radio:{id}"),
            MixKind::Artist(id) => format!("artist:{id}"),
            MixKind::Track(id) => format!("track:{id}"),
            MixKind::Page(target) => format!("page:{target}"),
        }
    }

    /// True for sources that yield tracks (everything but [`MixKind::Page`]).
    pub fn is_playable(&self) -> bool {
        !matches!(self, MixKind::Page(_))
    }
}

/// The user's Flow.
pub fn flow_mix() -> Mix {
    Mix {
        id: MixKind::Flow { config: None }.id(),
        title: "Flow".to_owned(),
        subtitle: None,
        picture: Picture::default(),
    }
}

/// A mix of tracks like this artist's.
pub fn artist_mix(artist_id: Id, artist_name: &str, picture: Picture) -> Mix {
    Mix {
        id: MixKind::Artist(artist_id).id(),
        title: format!("{artist_name} mix"),
        subtitle: None,
        picture,
    }
}

/// A mix of tracks like this one.
pub fn track_mix(track: &dz_core::Track) -> Mix {
    Mix {
        id: MixKind::Track(track.id).id(),
        title: format!("{} mix", track.title),
        subtitle: Some(track.artist_names()),
        picture: track.album.cover.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for kind in [
            MixKind::Flow { config: None },
            MixKind::Flow {
                config: Some("motivation".into()),
            },
            MixKind::SmartTracklist("abc123".into()),
            MixKind::Radio(30_771),
            MixKind::Artist(27),
            MixKind::Track(3_135_556),
            MixKind::Page("channels/rock".into()),
        ] {
            assert_eq!(MixKind::parse(&kind.id()), Some(kind));
        }
        assert_eq!(MixKind::parse("artist:x"), None);
        assert_eq!(MixKind::parse("radio:"), None);
        assert_eq!(MixKind::parse("bogus:1"), None);
        assert!(!MixKind::Page("x".into()).is_playable());
    }

    #[test]
    fn helpers_build_ids() {
        assert_eq!(flow_mix().id, "flow");
        assert_eq!(
            artist_mix(27, "Daft Punk", Picture::default()).title,
            "Daft Punk mix"
        );
        let t = dz_core::Track {
            id: 9,
            title: "One".into(),
            ..Default::default()
        };
        assert_eq!(track_mix(&t).id, "track:9");
    }
}
