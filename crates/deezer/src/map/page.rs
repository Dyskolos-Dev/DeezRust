//! `page.get` (home, explore, channel pages) → sections.
//!
//! A page is `{sections: [{title, subtitle?, items: [{type, id, data, title, subtitle, target,
//! pictures: [{md5, type}]}]}]}`; `data` is the gateway object of the item.

use dz_core::{Item, Mix, Picture, Section};
use serde_json::Value;

use super::{gw, picture};
use crate::json::JsonExt;
use crate::mix::MixKind;

/// The item types this client asks pages for (and can map).
pub(crate) const SUPPORTED: [&str; 10] = [
    "album",
    "artist",
    "channel",
    "flow",
    "playlist",
    "radio",
    "show",
    "smarttracklist",
    "track",
    "episode",
];

/// The `gateway_input` query parameter of `page.get`.
pub(crate) fn gateway_input(page: &str, lang: &str) -> String {
    serde_json::json!({
        "PAGE": page,
        "VERSION": "2.5",
        "SUPPORT": {
            "grid": SUPPORTED,
            "horizontal-grid": SUPPORTED,
            "item-highlight": ["radio"],
            "large-card": ["album", "playlist", "show", "video-link"],
            "ads": [],
        },
        "LANG": lang,
        "OPTIONS": [],
    })
    .to_string()
}

/// The item's picture; category tiles only have the one of an item they link to.
fn item_picture(item: &Value) -> Picture {
    item.arr_of("pictures")
        .first()
        .or_else(|| item.field("image_linked_item"))
        .map(|p| {
            picture(
                p.str_of("md5"),
                &p.str_of("type").unwrap_or_else(|| "misc".to_owned()),
            )
        })
        .unwrap_or_default()
}

fn mix(kind: MixKind, item: &Value) -> Item {
    Item::Mix(Mix {
        id: kind.id(),
        title: item.str_of("title").unwrap_or_default(),
        subtitle: item
            .str_of("subtitle")
            .or_else(|| item.str_of("description")),
        picture: item_picture(item),
    })
}

/// One section item; `None` for kinds the model cannot show (ads, deeplinks, videos…).
pub(crate) fn item(it: &Value) -> Option<Item> {
    let kind = it.str_of("type")?;
    let data = it.field("data");
    let id = it.str_of("id");
    match kind.as_str() {
        "track" | "song" => gw::track(data?).map(Item::Track),
        "album" => gw::album(data?).map(Item::Album),
        "artist" => gw::artist(data?).map(Item::Artist),
        "playlist" => gw::playlist(data?).map(Item::Playlist),
        "show" => gw::podcast(data?).map(Item::Podcast),
        "episode" => gw::episode(data?).map(Item::Episode),
        "flow" => {
            // The main Flow tile has id "flow" (or the user id); mood / genre flows have their
            // config id.
            let config = id.filter(|id| id != "flow" && !id.chars().all(|c| c.is_ascii_digit()));
            Some(mix(MixKind::Flow { config }, it))
        }
        "smarttracklist" => Some(mix(MixKind::SmartTracklist(id?), it)),
        "radio" => {
            let radio = id
                .and_then(|id| id.parse().ok())
                .or_else(|| data.and_then(|d| d.u64_of("RADIO_ID")))?;
            Some(mix(MixKind::Radio(radio), it))
        }
        "channel" => {
            let target = it.str_of("target")?;
            Some(mix(
                MixKind::Page(target.trim_start_matches('/').to_owned()),
                it,
            ))
        }
        _ => None,
    }
}

/// The sections of a page; empty sections are left out.
pub(crate) fn sections(results: &Value) -> Vec<Section> {
    results
        .arr_of("sections")
        .iter()
        .filter_map(|s| {
            let items: Vec<Item> = s.arr_of("items").iter().filter_map(item).collect();
            (!items.is_empty()).then(|| Section {
                title: s.str_of("title").unwrap_or_default(),
                subtitle: s.str_of("subtitle"),
                items,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixture;

    #[test]
    fn home_page_sections() {
        let v = fixture("gw_page_home.json");
        let s = sections(&v["results"]);
        let titles: Vec<&str> = s.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Flow", "Made for you", "Recently played", "Explore"],
            "ad section dropped"
        );
        assert_eq!(s[1].subtitle.as_deref(), Some("Mixes picked for you"));

        match &s[0].items[0] {
            Item::Mix(m) => {
                assert_eq!(m.id, "flow");
                assert_eq!(m.title, "Flow");
                assert_eq!(m.picture.kind, "misc");
            }
            other => panic!("{other:?}"),
        }
        match &s[0].items[1] {
            Item::Mix(m) => assert_eq!(m.id, "flow:motivation"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(&s[1].items[0], Item::Mix(m) if m.id == "smarttracklist:abc123def"));
        assert!(matches!(&s[1].items[1], Item::Playlist(p) if p.id == 1_479_458_365));
        assert!(matches!(&s[2].items[0], Item::Album(a) if a.id == 302_127));
        assert!(matches!(&s[2].items[1], Item::Artist(a) if a.id == 27));
        assert!(matches!(&s[2].items[2], Item::Track(t) if t.id == 3_135_556));
        assert!(matches!(&s[2].items[3], Item::Podcast(p) if p.id == 1_234));
        match &s[3].items[0] {
            Item::Mix(m) => assert_eq!(
                MixKind::parse(&m.id),
                Some(MixKind::Page("channels/rock".into()))
            ),
            other => panic!("{other:?}"),
        }
        assert!(matches!(&s[3].items[1], Item::Mix(m) if m.id == "radio:30771"));
        match &s[3].items[2] {
            Item::Mix(m) => {
                assert_eq!(m.id, "page:channels/chill");
                assert_eq!(m.picture.md5, "a4e3bd69027bc7e530e32a2511f6583a");
                assert_eq!(m.picture.kind, "playlist");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn gateway_input_is_json() {
        let v: Value = serde_json::from_str(&gateway_input("home", "fr")).unwrap();
        assert_eq!(v["PAGE"], "home");
        assert_eq!(v["LANG"], "fr");
        assert!(v["SUPPORT"]["grid"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "flow"));
    }
}
