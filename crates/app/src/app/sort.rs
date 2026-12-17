//! Sorting and filtering what the user browses: a playlist's tracks, the favourites, and the
//! library's playlists, albums, artists and podcasts. A list is never reordered in place: what is
//! shown is a list of indices into it, worked out once and kept until the list, its order or the
//! filter changes. Playing, queueing and adding to a playlist take the tracks in that order.
use super::{App, Message, Task, TrackSource};
use crate::route::Route;
use dz_core::settings::{SortKey, SortOrder, Sorting};
use dz_core::{Album, Artist, Id, Playlist, Podcast, Track};
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;

/// The kinds of list that keep an order of their own, the same for every list of the kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortList {
    /// The tracks of a playlist.
    Tracks,
    Favourites,
    Playlists,
    Albums,
    Artists,
    Podcasts,
}

impl SortList {
    /// The orders the list offers, Deezer's first.
    pub fn keys(self) -> &'static [SortKey] {
        use SortKey::*;
        match self {
            SortList::Tracks | SortList::Favourites => {
                &[Default, Added, Title, Artist, Album, Duration]
            }
            SortList::Playlists => &[Default, Title, Tracks],
            SortList::Albums => &[Default, Title, Artist, Release],
            SortList::Artists | SortList::Podcasts => &[Default, Title],
        }
    }

    /// Its order in `sorting`; one it does not offer (from a newer DeezRust) is Deezer's.
    pub fn order(self, sorting: &Sorting) -> SortOrder {
        let order = *self.slot_of(sorting);
        if self.keys().contains(&order.key) {
            order
        } else {
            SortOrder::default()
        }
    }

    fn slot_of(self, sorting: &Sorting) -> &SortOrder {
        match self {
            SortList::Tracks => &sorting.tracks,
            SortList::Favourites => &sorting.favourites,
            SortList::Playlists => &sorting.playlists,
            SortList::Albums => &sorting.albums,
            SortList::Artists => &sorting.artists,
            SortList::Podcasts => &sorting.podcasts,
        }
    }

    fn slot(self, sorting: &mut Sorting) -> &mut SortOrder {
        match self {
            SortList::Tracks => &mut sorting.tracks,
            SortList::Favourites => &mut sorting.favourites,
            SortList::Playlists => &mut sorting.playlists,
            SortList::Albums => &mut sorting.albums,
            SortList::Artists => &mut sorting.artists,
            SortList::Podcasts => &mut sorting.podcasts,
        }
    }

    /// The list a track source is shown in, and which one of the kind, when it can be sorted.
    fn of_source(source: &TrackSource) -> Option<(SortList, Id)> {
        match source {
            TrackSource::Playlist(id) => Some((SortList::Tracks, *id)),
            TrackSource::Favourites => Some((SortList::Favourites, 0)),
            _ => None,
        }
    }
}

/// `s` as it is compared: lower case, accents and ligatures undone (é = e, œ = oe), so that
/// "Été" comes with "ete" and not after "z". Nothing else changes: "L'" stays where it is.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ß' => out.push_str("ss"),
            'ĳ' => out.push_str("ij"),
            // Combining accents, from text written decomposed.
            '\u{300}'..='\u{36f}' => {}
            '\u{e0}'..='\u{ff}' => out.push(char::from(LATIN_1[c as usize - 0xe0])),
            '\u{100}'..='\u{17f}' => out.push(char::from(LATIN_EXT_A[c as usize - 0x100])),
            c => out.push(c),
        }
    }
    out
}

/// The letter under each of U+00E0 to U+00FF (lower case only: `fold` lowers first); `÷` and
/// `þ` stay as they are, `æ` is handled before.
const LATIN_1: [u8; 32] = *b"aaaaaa?ceeeeiiiidnooooo\xf7ouuuuy\xfey";
/// The letter under each of U+0100 to U+017F, the ligatures (ĳ, œ) handled before.
const LATIN_EXT_A: [u8; 128] = *b"aaaaaaccccccccddddeeeeeeeeeegggggggghhhhiiiiiiiiii??jjkkkllllllllllnnnnnnnnnoooooo??rrrrrrssssssssttttttuuuuuuuuuuuuwwyyyzzzzzzs";

/// What an item is compared by, after the order's key: `None` (no date known) comes last
/// whichever the direction.
type Key = Option<(String, String, u64)>;

fn text(s: &str) -> Key {
    Some((fold(s), String::new(), 0))
}

fn number(n: u64) -> Key {
    Some((String::new(), String::new(), n))
}

fn names(artists: &[dz_core::ArtistRef]) -> String {
    let names: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
    fold(&names.join(", "))
}

/// Something a list can be sorted and filtered by.
pub trait Sortable {
    /// Changes when the item changes in a way that may move it.
    fn stamp(&self, hasher: &mut DefaultHasher);
    /// Its key for `key`; `None` when it has none (no date known).
    fn key(&self, key: SortKey) -> Key;
    /// The text a filter looks into.
    fn haystack(&self) -> String;
}

impl Sortable for Track {
    fn stamp(&self, hasher: &mut DefaultHasher) {
        (self.id, &self.title, self.added_at).hash(hasher);
    }

    fn key(&self, key: SortKey) -> Key {
        // Within an album: in the album's order.
        let place = u64::from(self.disk_number.unwrap_or(1)) * 10_000
            + u64::from(self.track_number.unwrap_or(0));
        match key {
            SortKey::Added => self.added_at.and_then(number),
            SortKey::Title => Some((fold(&self.title), names(&self.artists), 0)),
            SortKey::Artist => Some((names(&self.artists), fold(&self.album.title), place)),
            SortKey::Album => Some((fold(&self.album.title), names(&self.artists), place)),
            SortKey::Duration => number(self.duration_secs.into()),
            SortKey::Default | SortKey::Release | SortKey::Tracks => number(0),
        }
    }

    fn haystack(&self) -> String {
        let artists = names(&self.artists);
        let version = self.version.as_deref().unwrap_or_default();
        fold(&format!(
            "{} {version} {artists} {}",
            self.title, self.album.title
        ))
    }
}

impl Sortable for Playlist {
    fn stamp(&self, hasher: &mut DefaultHasher) {
        (self.id, &self.title, self.track_count).hash(hasher);
    }

    fn key(&self, key: SortKey) -> Key {
        match key {
            SortKey::Title => text(&self.title),
            SortKey::Tracks => number(self.track_count.into()),
            _ => number(0),
        }
    }

    fn haystack(&self) -> String {
        fold(&self.title)
    }
}

impl Sortable for Album {
    fn stamp(&self, hasher: &mut DefaultHasher) {
        (self.id, &self.title, &self.release_date).hash(hasher);
    }

    fn key(&self, key: SortKey) -> Key {
        match key {
            SortKey::Title => Some((fold(&self.title), names(&self.artists), 0)),
            SortKey::Artist => {
                let date = self.release_date.clone().unwrap_or_default();
                Some((names(&self.artists), date + &fold(&self.title), 0))
            }
            SortKey::Release => {
                let date = self.release_date.clone().filter(|d| !d.is_empty())?;
                Some((date, fold(&self.title), 0))
            }
            _ => number(0),
        }
    }

    fn haystack(&self) -> String {
        fold(&format!("{} {}", self.title, names(&self.artists)))
    }
}

impl Sortable for Artist {
    fn stamp(&self, hasher: &mut DefaultHasher) {
        (self.id, &self.name).hash(hasher);
    }

    fn key(&self, key: SortKey) -> Key {
        match key {
            SortKey::Title => text(&self.name),
            _ => number(0),
        }
    }

    fn haystack(&self) -> String {
        fold(&self.name)
    }
}

impl Sortable for Podcast {
    fn stamp(&self, hasher: &mut DefaultHasher) {
        (self.id, &self.title).hash(hasher);
    }

    fn key(&self, key: SortKey) -> Key {
        match key {
            SortKey::Title => text(&self.title),
            _ => number(0),
        }
    }

    fn haystack(&self) -> String {
        fold(&self.title)
    }
}

/// The indices of `items` in the order `by`, keeping those `filter` finds (every word of it,
/// anywhere in the title, the artists or the album). Equal items keep their order: the sort is
/// stable, whichever the direction.
pub fn order<T: Sortable>(items: &[T], by: SortOrder, filter: &str) -> Vec<usize> {
    let words: Vec<String> = fold(filter).split_whitespace().map(str::to_owned).collect();
    let mut shown: Vec<usize> = if words.is_empty() {
        (0..items.len()).collect()
    } else {
        (0..items.len())
            .filter(|&i| {
                let haystack = items[i].haystack();
                words.iter().all(|w| haystack.contains(w.as_str()))
            })
            .collect()
    };
    if by.key == SortKey::Default {
        if by.descending {
            shown.reverse();
        }
        return shown;
    }
    let keys: HashMap<usize, Key> = shown.iter().map(|&i| (i, items[i].key(by.key))).collect();
    shown.sort_by(|a, b| match (&keys[a], &keys[b]) {
        (Some(a), Some(b)) if by.descending => b.cmp(a),
        (Some(a), Some(b)) => a.cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });
    shown
}

/// `tracks` in the order `by`.
pub fn sorted(tracks: Vec<Track>, by: SortOrder) -> Vec<Track> {
    if by == SortOrder::default() {
        return tracks;
    }
    let order = order(&tracks, by, "");
    let mut slots: Vec<Option<Track>> = tracks.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

/// An order worked out, and the stamp of what it was worked out from.
type Memo = (u64, Rc<[usize]>);

/// The orders worked out, by list.
#[derive(Default)]
pub struct Shown {
    memo: RefCell<HashMap<(SortList, Id), Memo>>,
}

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shown").finish_non_exhaustive()
    }
}

/// Lists remembered at most: one per playlist visited, and the library's.
const MEMO_SIZE: usize = 32;

impl Shown {
    /// The order of `items`, the `id`th list of the kind `list`, as `by` and `filter` say.
    pub fn of<T: Sortable>(
        &self,
        (list, id): (SortList, Id),
        items: &[T],
        by: SortOrder,
        filter: &str,
    ) -> Rc<[usize]> {
        let mut hasher = DefaultHasher::new();
        items.len().hash(&mut hasher);
        items.iter().for_each(|item| item.stamp(&mut hasher));
        (by, filter).hash(&mut hasher);
        let stamp = hasher.finish();
        if let Some((seen, order)) = self.memo.borrow().get(&(list, id)) {
            if *seen == stamp {
                return order.clone();
            }
        }
        let order: Rc<[usize]> = order(items, by, filter).into();
        let mut memo = self.memo.borrow_mut();
        if memo.len() >= MEMO_SIZE {
            memo.clear();
        }
        memo.insert((list, id), (stamp, order.clone()));
        order
    }
}

/// The tracks of a list as shown: the whole list and the indices of the rows.
pub struct ShownTracks<'a> {
    pub tracks: &'a [Track],
    pub order: Rc<[usize]>,
}

impl ShownTracks<'_> {
    /// Shown as Deezer gives them, every one.
    pub fn is_as_given(&self) -> bool {
        self.order.len() == self.tracks.len() && self.order.iter().enumerate().all(|(n, i)| n == *i)
    }
}

impl App {
    /// The order of a kind of list.
    pub fn sort_order(&self, list: SortList) -> SortOrder {
        list.order(&self.settings.sorting)
    }

    /// What the filter of a track list holds.
    pub fn track_filter(&self, source: &TrackSource) -> &str {
        match &self.track_filter {
            Some((shown, text)) if shown == source => text,
            _ => "",
        }
    }

    /// The tracks of a playlist or of the favourites, in the order they are shown.
    pub fn shown_tracks(&self, source: &TrackSource) -> Option<ShownTracks<'_>> {
        let (list, id) = SortList::of_source(source)?;
        let tracks: &[Track] = match source {
            TrackSource::Playlist(id) => &self.playlists.get(id)?.get()?.tracks,
            _ => self.library.favourites.get()?,
        };
        let by = self.sort_order(list);
        let order = self
            .shown
            .of((list, id), tracks, by, self.track_filter(source));
        Some(ShownTracks { tracks, order })
    }

    /// The tracks of `source` in the order they are shown, when that order can differ from
    /// Deezer's; `None` for the other sources.
    pub(super) fn shown_source(&self, source: &TrackSource) -> Option<Cow<'_, [Track]>> {
        let shown = self.shown_tracks(source)?;
        if shown.is_as_given() {
            return Some(Cow::Borrowed(shown.tracks));
        }
        let tracks = shown.order.iter().map(|&i| shown.tracks[i].clone());
        Some(Cow::Owned(tracks.collect()))
    }

    /// The order of one of the library's lists.
    pub fn shown_items<T: Sortable>(&self, list: SortList, items: &[T]) -> Rc<[usize]> {
        self.shown.of((list, 0), items, self.sort_order(list), "")
    }

    /// The user picked `key` for `list`: again the same one turns it around.
    pub(super) fn choose_sort(&mut self, list: SortList, key: SortKey) -> Task<Message> {
        let chosen = self.sort_order(list).choose(key);
        *list.slot(&mut self.settings.sorting) = chosen;
        self.settings_dirty = Some(Instant::now());
        Task::none()
    }

    /// Turns the order of `list` around.
    pub(super) fn flip_sort(&mut self, list: SortList) -> Task<Message> {
        let flipped = self.sort_order(list).flipped();
        *list.slot(&mut self.settings.sorting) = flipped;
        self.settings_dirty = Some(Instant::now());
        Task::none()
    }

    /// The page shows a track list with a filter (Ctrl+F goes there rather than to the search).
    pub(super) fn filters_tracks(&self) -> bool {
        match self.history.current() {
            Route::Playlist(id) => self
                .playlists
                .get(id)
                .and_then(|p| p.get())
                .is_some_and(|p| !p.tracks.is_empty()),
            Route::Favourites => self.library.favourites.get().is_some_and(|t| !t.is_empty()),
            _ => false,
        }
    }

    pub(super) fn filter_tracks(&mut self, source: TrackSource, text: String) -> Task<Message> {
        self.track_filter = Some((source, text));
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_undoes_case_accents_and_ligatures() {
        assert_eq!(fold("ÀÉÎÕÜÇÑŸ àéîõüçñÿ"), "aeioucny aeioucny");
        assert_eq!(fold("Łódź Śląsk Čech Ő"), "lodz slask cech o");
        assert_eq!(fold("Œuvre Æther Straße"), "oeuvre aether strasse");
        // Written decomposed: e + combining acute.
        assert_eq!(fold("Cafe\u{301}"), "cafe");
        assert_eq!(fold("L'Été ÷ 2"), "l'ete ÷ 2");
        assert_eq!(fold("Дом 東京"), "дом 東京");
    }

    #[test]
    fn every_list_offers_deezer_order_first() {
        for list in [
            SortList::Tracks,
            SortList::Favourites,
            SortList::Playlists,
            SortList::Albums,
            SortList::Artists,
            SortList::Podcasts,
        ] {
            assert_eq!(list.keys()[0], SortKey::Default);
            let mut sorting = Sorting::default();
            *list.slot(&mut sorting) = SortOrder::by(SortKey::Duration);
            let offered = list.keys().contains(&SortKey::Duration);
            let expected = if offered {
                SortOrder::by(SortKey::Duration)
            } else {
                SortOrder::default()
            };
            assert_eq!(list.order(&sorting), expected, "{list:?}");
        }
    }
}
