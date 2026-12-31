//! The play queue: order, current position, shuffle and repeat. Pure logic, no audio.
use dz_core::model::Track;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    /// Loop the whole queue.
    All,
    /// Replay the current track when it ends (next/previous still move).
    One,
}

/// What the UI shows: the tracks in play order and where playback is. Also all it takes to put the
/// queue back later ([`crate::Player::restore`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct QueueSnapshot {
    pub tracks: Vec<Track>,
    pub current: Option<usize>,
    pub shuffle: bool,
    /// With shuffle on, the order that comes back once it is off, as indices of `tracks`.
    pub original: Vec<usize>,
    pub repeat: RepeatMode,
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// Unique within the queue: the same track may be queued twice.
    pub uid: u64,
    pub track: Track,
}

/// Small deterministic PRNG (SplitMix64) for shuffling.
#[derive(Debug, Clone)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            items.swap(i, j);
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Queue {
    /// Play order (shuffled when shuffle is on).
    entries: Vec<Entry>,
    current: Option<usize>,
    shuffle: bool,
    /// The order to restore when shuffle is turned off (uids).
    original: Vec<u64>,
    repeat: RepeatMode,
    next_uid: u64,
    rng: Rng,
}

impl Queue {
    pub(crate) fn new(seed: u64) -> Self {
        Self {
            entries: Vec::new(),
            current: None,
            shuffle: false,
            original: Vec::new(),
            repeat: RepeatMode::Off,
            next_uid: 1,
            rng: Rng(seed),
        }
    }

    fn make_entries(&mut self, tracks: Vec<Track>) -> Vec<Entry> {
        tracks
            .into_iter()
            .map(|track| {
                let uid = self.next_uid;
                self.next_uid += 1;
                Entry { uid, track }
            })
            .collect()
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub(crate) fn current(&self) -> Option<&Entry> {
        self.current.and_then(|i| self.entries.get(i))
    }

    pub(crate) fn get(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }

    pub(crate) fn index_of(&self, uid: u64) -> Option<usize> {
        self.entries.iter().position(|e| e.uid == uid)
    }

    pub(crate) fn snapshot(&self) -> QueueSnapshot {
        let original = if self.shuffle {
            let entries = self.entries.iter().enumerate();
            let at: HashMap<u64, usize> = entries.map(|(i, e)| (e.uid, i)).collect();
            let order = self.original.iter();
            order.filter_map(|uid| at.get(uid).copied()).collect()
        } else {
            Vec::new()
        };
        QueueSnapshot {
            tracks: self.entries.iter().map(|e| e.track.clone()).collect(),
            current: self.current,
            shuffle: self.shuffle,
            original,
            repeat: self.repeat,
        }
    }

    /// The queue `saved` was taken of, in place of this one. Indices out of range are ignored: it
    /// may come from a file.
    pub(crate) fn restore(&mut self, saved: QueueSnapshot) {
        self.entries = self.make_entries(saved.tracks);
        self.current = saved.current.filter(|c| *c < self.entries.len());
        self.shuffle = saved.shuffle;
        self.repeat = saved.repeat;
        self.original.clear();
        if saved.shuffle {
            let order = saved.original.into_iter();
            let uids = order.filter_map(|i| self.entries.get(i).map(|e| e.uid));
            self.original.extend(uids);
        }
    }

    /// Replaces the queue; `start` becomes current (clamped). With shuffle on, the start track
    /// comes first and the rest is shuffled.
    pub(crate) fn set(&mut self, tracks: Vec<Track>, start: usize) {
        self.entries = self.make_entries(tracks);
        self.current = if self.entries.is_empty() {
            None
        } else {
            Some(start.min(self.entries.len() - 1))
        };
        self.original.clear();
        if self.shuffle {
            self.shuffle_entries();
        }
    }

    pub(crate) fn append(&mut self, tracks: Vec<Track>) {
        let new = self.make_entries(tracks);
        if self.shuffle {
            self.original.extend(new.iter().map(|e| e.uid));
        }
        self.entries.extend(new);
    }

    /// Inserts tracks right after the current one (at the front when there is none).
    pub(crate) fn insert_next(&mut self, tracks: Vec<Track>) {
        let new = self.make_entries(tracks);
        let at = self.current.map_or(0, |c| c + 1);
        if self.shuffle {
            let orig_at = self
                .current()
                .and_then(|cur| self.original.iter().position(|u| *u == cur.uid))
                .map_or(0, |p| p + 1);
            for (k, e) in new.iter().enumerate() {
                self.original.insert(orig_at + k, e.uid);
            }
        }
        for (k, e) in new.into_iter().enumerate() {
            self.entries.insert(at + k, e);
        }
    }

    /// Removes the entry at `index`. Returns whether it was the current one; the current index
    /// then points to the entry that followed it (or None past the end).
    pub(crate) fn remove(&mut self, index: usize) -> Option<bool> {
        if index >= self.entries.len() {
            return None;
        }
        let removed = self.entries.remove(index);
        self.original.retain(|u| *u != removed.uid);
        let was_current = self.current == Some(index);
        self.current = match self.current {
            Some(c) if c > index => Some(c - 1),
            Some(c) if c == index && c >= self.entries.len() => None,
            other => other,
        };
        Some(was_current)
    }

    /// Moves an entry to the index `to` (its index after the move); the current track stays
    /// current. Returns whether anything moved. With shuffle on, the entry also follows its new
    /// neighbour in the order to restore, as a track inserted there does.
    pub(crate) fn move_item(&mut self, from: usize, to: usize) -> bool {
        let len = self.entries.len();
        if from >= len || to >= len || from == to {
            return false;
        }
        let current_uid = self.current().map(|e| e.uid);
        let e = self.entries.remove(from);
        let uid = e.uid;
        self.entries.insert(to, e);
        self.current = current_uid.and_then(|u| self.index_of(u));
        if self.shuffle {
            self.original.retain(|u| *u != uid);
            let place = |uid: u64| self.original.iter().position(|u| *u == uid);
            let at = match to.checked_sub(1) {
                Some(before) => place(self.entries[before].uid).map(|p| p + 1),
                None => place(self.entries[1].uid),
            };
            self.original.insert(at.unwrap_or(self.original.len()), uid);
        }
        true
    }

    /// Removes what comes after the current entry (everything when there is none). Returns
    /// whether there was anything.
    pub(crate) fn clear_upcoming(&mut self) -> bool {
        let keep = self.current.map_or(0, |c| c + 1);
        if keep >= self.entries.len() {
            return false;
        }
        for removed in self.entries.split_off(keep) {
            self.original.retain(|u| *u != removed.uid);
        }
        true
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.original.clear();
        self.current = None;
    }

    pub(crate) fn set_repeat(&mut self, repeat: RepeatMode) {
        self.repeat = repeat;
    }

    /// Shuffle on: the current track moves first and the others are shuffled after it.
    /// Shuffle off: the order from before shuffling comes back (with later additions).
    pub(crate) fn set_shuffle(&mut self, on: bool) {
        if on == self.shuffle {
            return;
        }
        self.shuffle = on;
        if on {
            self.shuffle_entries();
        } else {
            let current_uid = self.current().map(|e| e.uid);
            let rank = |uid: u64, original: &[u64]| {
                original
                    .iter()
                    .position(|u| *u == uid)
                    .unwrap_or(usize::MAX)
            };
            let original = std::mem::take(&mut self.original);
            self.entries.sort_by_key(|e| rank(e.uid, &original));
            self.current = current_uid.and_then(|u| self.index_of(u));
        }
    }

    fn shuffle_entries(&mut self) {
        self.original = self.entries.iter().map(|e| e.uid).collect();
        let rest_from = match self.current {
            Some(c) => {
                let cur = self.entries.remove(c);
                self.entries.insert(0, cur);
                self.current = Some(0);
                1
            }
            None => 0,
        };
        let mut rng = self.rng.clone();
        rng.shuffle(&mut self.entries[rest_from..]);
        self.rng = rng;
    }

    /// The index that follows the current one. `auto`: the current track ended by itself
    /// (repeat-one replays it); otherwise the user pressed next.
    pub(crate) fn peek_next(&self, auto: bool) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let Some(cur) = self.current else {
            return Some(0);
        };
        if auto && self.repeat == RepeatMode::One {
            return Some(cur.min(self.entries.len() - 1));
        }
        if cur + 1 < self.entries.len() {
            Some(cur + 1)
        } else if self.repeat != RepeatMode::Off {
            Some(0)
        } else {
            None
        }
    }

    pub(crate) fn advance(&mut self, auto: bool) -> Option<usize> {
        let next = self.peek_next(auto)?;
        self.current = Some(next);
        Some(next)
    }

    /// Moves to the previous entry; None at the start (without repeat): restart the track.
    pub(crate) fn go_previous(&mut self) -> Option<usize> {
        let cur = self.current?;
        let prev = if cur > 0 {
            cur - 1
        } else if self.repeat != RepeatMode::Off && !self.entries.is_empty() {
            self.entries.len() - 1
        } else {
            return None;
        };
        self.current = Some(prev);
        Some(prev)
    }

    pub(crate) fn jump(&mut self, index: usize) -> Option<usize> {
        if index < self.entries.len() {
            self.current = Some(index);
            Some(index)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: u64) -> Track {
        Track {
            id,
            title: format!("t{id}"),
            ..Default::default()
        }
    }

    fn ids(q: &Queue) -> Vec<u64> {
        q.entries.iter().map(|e| e.track.id).collect()
    }

    fn queue(n: u64, start: usize) -> Queue {
        let mut q = Queue::new(42);
        q.set((1..=n).map(t).collect(), start);
        q
    }

    #[test]
    fn set_and_walk_with_repeat_off() {
        let mut q = queue(3, 0);
        assert_eq!(q.current().unwrap().track.id, 1);
        assert_eq!(q.advance(true), Some(1));
        assert_eq!(q.advance(false), Some(2));
        assert_eq!(q.peek_next(true), None);
        assert_eq!(q.advance(true), None);
        assert_eq!(q.current_index(), Some(2), "stays on the last track");
        assert_eq!(q.go_previous(), Some(1));
        assert_eq!(q.go_previous(), Some(0));
        assert_eq!(q.go_previous(), None, "start of queue: restart");
        let mut q = queue(3, 99);
        assert_eq!(q.current_index(), Some(2), "start is clamped");
        q.set(vec![], 0);
        assert_eq!(q.current_index(), None);
        assert_eq!(q.peek_next(false), None);
    }

    #[test]
    fn repeat_all_and_one() {
        let mut q = queue(3, 2);
        q.set_repeat(RepeatMode::All);
        assert_eq!(q.peek_next(true), Some(0));
        assert_eq!(q.advance(true), Some(0));
        assert_eq!(q.go_previous(), Some(2), "previous wraps too");

        q.set_repeat(RepeatMode::One);
        assert_eq!(q.peek_next(true), Some(2), "track end replays it");
        assert_eq!(q.peek_next(false), Some(0), "next still moves on");
        q.jump(1);
        assert_eq!(q.advance(true), Some(1));
        assert_eq!(q.advance(false), Some(2));
    }

    #[test]
    fn shuffle_keeps_current_and_unshuffle_restores_order() {
        let mut q = queue(20, 7);
        q.set_shuffle(true);
        assert_eq!(q.current_index(), Some(0));
        assert_eq!(q.current().unwrap().track.id, 8);
        let shuffled = ids(&q);
        assert_ne!(shuffled, (1..=20).collect::<Vec<_>>());
        let mut sorted = shuffled.clone();
        sorted.sort();
        assert_eq!(sorted, (1..=20).collect::<Vec<_>>(), "same tracks");

        q.advance(false);
        q.advance(false);
        let playing = q.current().unwrap().track.id;
        q.set_shuffle(false);
        assert_eq!(ids(&q), (1..=20).collect::<Vec<_>>());
        assert_eq!(q.current().unwrap().track.id, playing);
        assert_eq!(q.current_index(), Some(playing as usize - 1));
    }

    #[test]
    fn edits_while_shuffled_survive_unshuffle() {
        let mut q = queue(5, 1); // current: 2
        q.set_shuffle(true);
        q.append(vec![t(6)]);
        q.insert_next(vec![t(7)]);
        assert_eq!(
            q.get(1).unwrap().track.id,
            7,
            "play next goes right after current"
        );
        let idx = ids(&q).iter().position(|i| *i == 4).unwrap();
        q.remove(idx);
        q.set_shuffle(false);
        assert_eq!(ids(&q), vec![1, 2, 7, 3, 5, 6]);
        assert_eq!(q.current().unwrap().track.id, 2);
    }

    #[test]
    fn remove_move_clear() {
        let mut q = queue(5, 2); // current: 3
        assert_eq!(q.remove(0), Some(false));
        assert_eq!(q.current().unwrap().track.id, 3);
        assert_eq!(q.remove(1), Some(true), "removing the current entry");
        assert_eq!(
            q.current().unwrap().track.id,
            4,
            "the next one takes its place"
        );
        assert_eq!(q.remove(9), None);

        let mut q = queue(5, 4);
        assert_eq!(q.remove(4), Some(true));
        assert_eq!(q.current_index(), None, "removed the last, current one");

        let mut q = queue(5, 1); // current: 2
        assert!(q.move_item(1, 4));
        assert_eq!(ids(&q), vec![1, 3, 4, 5, 2]);
        assert_eq!(q.current_index(), Some(4));
        assert!(q.move_item(0, 3));
        assert_eq!(ids(&q), vec![3, 4, 5, 1, 2]);
        assert_eq!(q.current().unwrap().track.id, 2);
        assert!(!q.move_item(0, 9));
        assert!(!q.move_item(9, 0));
        assert!(!q.move_item(2, 2), "nothing moved");
        assert_eq!(ids(&q), vec![3, 4, 5, 1, 2]);

        q.clear();
        assert!(q.is_empty());
        assert_eq!(q.current_index(), None);
    }

    #[test]
    fn moves_around_the_current_track() {
        // (from, to), the order after it, where the current track (3) is then.
        for ((from, to), order, current) in [
            ((3, 4), [1, 2, 3, 5, 4], 2), // after it
            ((4, 3), [1, 2, 3, 5, 4], 2), // play next
            ((0, 1), [2, 1, 3, 4, 5], 2), // before it
            ((0, 2), [2, 3, 1, 4, 5], 1), // across it, right after it
            ((4, 0), [5, 1, 2, 3, 4], 3), // last to first
            ((0, 4), [2, 3, 4, 5, 1], 1), // first to last
            ((4, 2), [1, 2, 5, 3, 4], 3), // to its very place: it makes room
            ((2, 0), [3, 1, 2, 4, 5], 0), // itself
        ] {
            let mut q = queue(5, 2);
            assert!(q.move_item(from, to));
            assert_eq!(ids(&q), order, "{from} -> {to}");
            assert_eq!(q.current_index(), Some(current), "{from} -> {to}");
            assert_eq!(q.current().unwrap().track.id, 3, "{from} -> {to}");
        }
    }

    #[test]
    fn a_move_changes_what_follows_in_every_repeat_mode() {
        let next = |q: &Queue, auto| q.peek_next(auto).map(|i| q.get(i).unwrap().track.id);
        let mut q = queue(3, 2); // current: 3, the last
        q.move_item(0, 2);
        assert_eq!(next(&q, true), Some(1));

        let mut q = queue(3, 2);
        q.set_repeat(RepeatMode::All);
        q.move_item(1, 0);
        assert_eq!(next(&q, true), Some(2), "the new first one comes round");

        let mut q = queue(3, 0);
        q.set_repeat(RepeatMode::One);
        q.move_item(2, 1);
        assert_eq!(next(&q, true), Some(1), "the end replays the track");
        assert_eq!(next(&q, false), Some(3));
    }

    #[test]
    fn moves_while_shuffled_survive_unshuffle() {
        let mut q = queue(6, 1); // current: 2
        q.set_shuffle(true);
        let at = |q: &Queue, id| ids(q).iter().position(|i| *i == id).unwrap();
        // "Play next", twice: the last one asked for comes first.
        q.move_item(at(&q, 6), 1);
        q.move_item(at(&q, 1), 1);
        assert_eq!(ids(&q)[..3], [2, 1, 6]);
        // Dragged right after another one.
        let (from, after) = (at(&q, 3), at(&q, 5));
        q.move_item(from, if from < after { after } else { after + 1 });
        q.set_shuffle(false);
        assert_eq!(ids(&q), vec![2, 1, 6, 4, 5, 3]);
        assert_eq!(q.current_index(), Some(0));

        // To the front, before the current track.
        let mut q = queue(4, 2);
        q.set_shuffle(true);
        q.move_item(at(&q, 1), 0);
        q.set_shuffle(false);
        assert_eq!(ids(&q), vec![2, 1, 3, 4]);
        assert_eq!(q.current_index(), Some(2));
    }

    #[test]
    fn one_of_two_copies_moves_alone() {
        let mut q = Queue::new(7);
        q.set(vec![t(1), t(2), t(1), t(3)], 0);
        let second = q.get(2).unwrap().uid;
        assert!(q.move_item(2, 3));
        assert_eq!(ids(&q), vec![1, 2, 3, 1]);
        assert_eq!(q.get(3).unwrap().uid, second);
        assert_eq!(q.current_index(), Some(0), "the other copy still plays");
    }

    #[test]
    fn clearing_what_comes_next_keeps_the_rest() {
        let mut q = queue(5, 2);
        assert!(q.clear_upcoming());
        assert_eq!(ids(&q), vec![1, 2, 3]);
        assert_eq!(q.current_index(), Some(2));
        assert!(!q.clear_upcoming(), "nothing left to clear");

        let mut q = queue(5, 2);
        q.set_shuffle(true);
        q.advance(false);
        let played = {
            let mut kept = ids(&q)[..2].to_vec();
            kept.sort();
            kept
        };
        assert!(q.clear_upcoming());
        q.append(vec![t(9)]);
        q.set_shuffle(false);
        assert_eq!(ids(&q), [played, vec![9]].concat());

        // Nothing is current: all of it is to come.
        let mut q = queue(2, 1);
        q.remove(1);
        assert_eq!(q.current_index(), None);
        assert!(q.clear_upcoming());
        assert!(q.is_empty());
    }

    #[test]
    fn a_saved_queue_comes_back_whole() {
        let mut q = queue(20, 7);
        q.set_repeat(RepeatMode::All);
        q.set_shuffle(true);
        q.advance(false);
        q.insert_next(vec![t(8)]);
        q.remove(5);
        let saved = q.snapshot();
        let mut again = Queue::new(1);
        again.set(vec![t(99)], 0);
        again.restore(saved.clone());
        assert_eq!(again.snapshot(), saved);
        assert_eq!(again.current().unwrap().track, q.current().unwrap().track);
        // What was changed while shuffled, and the order from before, survive the way back.
        again.append(vec![t(30)]);
        q.append(vec![t(30)]);
        again.set_shuffle(false);
        q.set_shuffle(false);
        assert_eq!(ids(&again), ids(&q));
        assert_eq!(again.current_index(), q.current_index());
        assert!(again.snapshot().original.is_empty());
    }

    #[test]
    fn a_damaged_saved_queue_is_harmless() {
        let mut q = Queue::new(1);
        q.restore(QueueSnapshot {
            tracks: (1..=3).map(t).collect(),
            current: Some(3),
            shuffle: true,
            original: vec![2, 9, 2, 0],
            ..Default::default()
        });
        assert_eq!(q.current_index(), None);
        q.set_shuffle(false);
        assert_eq!(ids(&q), vec![3, 1, 2], "those without a place come last");
        q.restore(QueueSnapshot::default());
        assert!(q.is_empty());
    }

    #[test]
    fn insert_next_and_append() {
        let mut q = queue(3, 0);
        q.insert_next(vec![t(10), t(11)]);
        assert_eq!(ids(&q), vec![1, 10, 11, 2, 3]);
        q.append(vec![t(12)]);
        assert_eq!(ids(&q), vec![1, 10, 11, 2, 3, 12]);
        let mut empty = Queue::new(1);
        empty.insert_next(vec![t(5)]);
        assert_eq!(empty.peek_next(false), Some(0));
    }

    #[test]
    fn duplicate_tracks_have_distinct_uids() {
        let mut q = Queue::new(3);
        q.set(vec![t(1), t(1)], 0);
        assert_ne!(q.get(0).unwrap().uid, q.get(1).unwrap().uid);
        assert_eq!(q.len(), 2);
    }
}
