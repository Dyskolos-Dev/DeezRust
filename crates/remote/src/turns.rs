//! Which tracks of the queue the guests of a party asked for, and where the next one goes: after
//! the track playing, before the rest of the owner's queue, and one guest after the other. Whoever
//! asks for five tracks hears the first one no sooner than who asks for one.
//!
//! The queue belongs to the player, which only tells its tracks: [`Turns::told`] finds the ones of
//! the guests again after each change, whoever made it.
use dz_core::Id;
use std::collections::{HashMap, HashSet, VecDeque};

/// The tracks that one guest may have waiting.
pub const WAITING: usize = 5;

/// Why a track is not added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// It is the one playing.
    Playing,
    /// It is in the queue already, whoever added it.
    Waiting,
    /// This guest has [`WAITING`] tracks waiting.
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    guest: String,
    /// The owner put it elsewhere: it is no longer where the turns go on.
    moved: bool,
    /// On its way to its place: not taken for played yet.
    placing: bool,
}

/// A track that a guest asked for, wherever it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub guest: String,
    pub track: Id,
}

#[derive(Debug, Default)]
pub struct Turns {
    queue: Vec<Id>,
    playing: Option<usize>,
    /// One for each entry of `queue`.
    marks: Vec<Option<Mark>>,
    /// What the player is asked to add.
    expected: Vec<Asked>,
}

impl Turns {
    /// The queue is this one now. Forgets the tracks that were played. Returns whether its
    /// entries are not the same any more.
    pub fn told(&mut self, queue: Vec<Id>, playing: Option<usize>) -> bool {
        let changed = queue != self.queue;
        let mut marks = vec![None; queue.len()];
        if !self.expected.is_empty() || self.marks.iter().any(Option::is_some) {
            self.follow(&queue, &mut marks);
        }
        // Behind the one playing, or stopped after the last one.
        let played = playing.or(self.playing.filter(|_| playing.is_none()).map(|i| i + 1));
        for mark in marks.iter_mut().take(played.unwrap_or(0)) {
            if mark.as_ref().is_some_and(|m| !m.placing) {
                *mark = None;
            }
        }
        (self.queue, self.playing, self.marks) = (queue, playing, marks);
        changed
    }

    /// Gives their marks to the entries of `queue`. What is the same at both ends did not move;
    /// in between, the copies of one track keep their order.
    fn follow(&mut self, queue: &[Id], marks: &mut [Option<Mark>]) {
        let old = &self.queue;
        let shorter = old.len().min(queue.len());
        let same = |(a, b): &(&Id, &Id)| a == b;
        let start = old.iter().zip(queue).take_while(same).count();
        let backwards = old.iter().rev().zip(queue.iter().rev());
        let end = backwards.take(shorter - start).take_while(same).count();
        marks[..start].clone_from_slice(&self.marks[..start]);
        let (old_end, new_end) = (old.len() - end, queue.len() - end);
        marks[new_end..].clone_from_slice(&self.marks[old_end..]);

        let between = &self.marks[start..old_end];
        let ours = between.iter().zip(&old[start..old_end]);
        let ours = ours.filter(|(mark, _)| mark.is_some()).map(|(_, id)| *id);
        let ours: HashSet<Id> = ours.chain(self.expected.iter().map(|a| a.track)).collect();
        let mut places: HashMap<Id, VecDeque<usize>> = HashMap::new();
        for (index, id) in queue.iter().enumerate().take(new_end).skip(start) {
            if ours.contains(id) {
                places.entry(*id).or_default().push_back(index);
            }
        }
        let mut copies: HashMap<Id, usize> = HashMap::new();
        for id in old[start..old_end].iter().filter(|id| ours.contains(id)) {
            *copies.entry(*id).or_default() += 1;
        }
        for (mark, id) in between.iter().zip(&old[start..old_end]) {
            let Some(places) = places.get_mut(id) else {
                continue;
            };
            let left = copies
                .get_mut(id)
                .map_or(0, |n| std::mem::replace(n, *n - 1));
            // One of the copies is gone: rather the one of the owner.
            if mark.is_none() && left > places.len() {
                continue;
            }
            if let Some(index) = places.pop_front() {
                marks[index].clone_from(mark);
            }
        }
        // The others are still to come: the player told about something else first.
        self.expected.retain(|Asked { guest, track }| {
            let index = places.get_mut(track).and_then(VecDeque::pop_front);
            if let Some(index) = index {
                marks[index] = Some(Mark {
                    guest: guest.clone(),
                    moved: false,
                    placing: true,
                });
            }
            index.is_none()
        });
    }

    /// The first index after the track playing.
    fn first(&self) -> usize {
        self.playing.map_or(0, |i| i + 1).min(self.queue.len())
    }

    /// The tracks of the guests that are still to come, with their index.
    fn waiting(&self) -> impl Iterator<Item = (usize, &Mark)> {
        let marks = self.marks.iter().enumerate().skip(self.first());
        marks.filter_map(|(index, mark)| Some((index, mark.as_ref()?)))
    }

    /// Whether `guest` may add `track` now.
    pub fn check(&self, guest: &str, track: Id) -> Result<(), Refused> {
        if self.playing.and_then(|i| self.queue.get(i)) == Some(&track) {
            return Err(Refused::Playing);
        }
        if self.queue[self.first()..].contains(&track) {
            return Err(Refused::Waiting);
        }
        if self.waiting().filter(|(_, m)| m.guest == guest).count() >= WAITING {
            return Err(Refused::Full);
        }
        Ok(())
    }

    /// The player is about to add these: a queue that it tells soon holds them.
    pub fn expect(&mut self, asked: impl IntoIterator<Item = Asked>) {
        self.expected.extend(asked);
    }

    /// Whether some of them did not come yet.
    pub fn expecting(&self) -> bool {
        !self.expected.is_empty()
    }

    /// They will not come.
    pub fn give_up(&mut self) {
        self.expected.clear();
        self.arrived();
    }

    /// The index where a track of `guest` goes, `but` not counted if it is there already.
    ///
    /// The first track of each guest, then the second one of each, and so on: the turn of who is
    /// heard now comes last.
    fn place(&self, guest: &str, but: Option<usize>) -> usize {
        let heard = self.playing.and_then(|i| self.marks.get(i)?.as_ref());
        let heard = heard.map(|m| m.guest.as_str());
        let in_turn = || {
            let waiting = self.waiting();
            waiting.filter(move |(index, m)| !m.moved && Some(*index) != but)
        };
        let theirs = in_turn().filter(|(_, m)| m.guest == guest).count();
        let turn = (theirs, heard == Some(guest));
        let mut turns: HashMap<&str, usize> = HashMap::new();
        let mut before = None;
        for (index, mark) in in_turn() {
            let count = turns.entry(&mark.guest).or_default();
            if (*count, heard == Some(&mark.guest)) > turn {
                return before.map_or(index, |i| i + 1);
            }
            *count += 1;
            before = Some(index);
        }
        before.map_or(self.first(), |i| i + 1)
    }

    /// Where a track that `guest` is about to add goes.
    pub fn next_place(&self, guest: &str) -> usize {
        self.place(guest, None)
    }

    /// The move that puts the track just added by `guest` in its place, if it is not there. None
    /// too when the track is not in the queue: [`Turns::index`] tells.
    pub fn settle(&mut self, guest: &str, track: Id) -> Option<(usize, usize)> {
        let from = self.index(guest, track)?;
        let first = self.first();
        let to = if from >= first {
            let to = self.place(guest, Some(from));
            to - usize::from(from < to)
        } else if Some(from) == self.playing {
            from
        } else {
            // The track playing changed meanwhile, and left it behind. Out of there, it leaves
            // one place.
            first - 1
        };
        if from == to {
            self.arrived();
            return None;
        }
        Some((from, to))
    }

    /// Whatever was on its way is where it stays.
    pub fn arrived(&mut self) {
        for mark in self.marks.iter_mut().flatten() {
            mark.placing = false;
        }
    }

    /// Where a track of `guest` is, playing or to come.
    pub fn index(&self, guest: &str, track: Id) -> Option<usize> {
        let mut entries = self.marks.iter().zip(&self.queue);
        entries.position(|(m, id)| *id == track && m.as_ref().is_some_and(|m| m.guest == guest))
    }

    /// The index of the track of `guest` to take back: not once it plays.
    pub fn take_back(&self, guest: &str, track: Id) -> Option<usize> {
        self.index(guest, track).filter(|i| *i >= self.first())
    }

    /// The indexes of what `guest` has waiting, the last one first: they can be taken out in
    /// this order.
    pub fn all_of(&self, guest: &str) -> Vec<usize> {
        let theirs = self.waiting().filter(|(_, m)| m.guest == guest);
        let mut indexes: Vec<_> = theirs.map(|(index, _)| index).collect();
        indexes.reverse();
        indexes
    }

    /// The owner moves this entry.
    pub fn moved(&mut self, index: usize) {
        if let Some(Some(mark)) = self.marks.get_mut(index) {
            mark.moved = true;
        }
    }

    /// What waits, in order.
    pub fn list(&self) -> Vec<Asked> {
        let asked = self.waiting().map(|(index, mark)| Asked {
            guest: mark.guest.clone(),
            track: self.queue[index],
        });
        asked.collect()
    }

    /// The moves, one after the other, that put the tracks of the guests first again, in the
    /// order of `before`: the queue was shuffled.
    pub fn gather(&self, before: &[Asked]) -> Vec<(usize, usize)> {
        let first = self.first();
        let mut order: Vec<usize> = (0..self.queue.len()).collect();
        let mut moves = Vec::new();
        let mut to = first;
        for asked in before {
            let Some(entry) = self.take_back(&asked.guest, asked.track) else {
                continue;
            };
            let Some(from) = order.iter().position(|i| *i == entry) else {
                continue;
            };
            if from != to {
                order.remove(from);
                order.insert(to, entry);
                moves.push((from, to));
            }
            to += 1;
        }
        moves
    }

    /// Who asked for which entry, by index: the track playing and what comes.
    pub fn asked(&self) -> Vec<(usize, String)> {
        let marks = self.marks.iter().enumerate();
        let marks = marks.filter_map(|(index, m)| Some((index, m.as_ref()?.guest.clone())));
        marks.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A player that does as it is told, at once.
    #[derive(Default)]
    struct Player {
        queue: Vec<Id>,
        playing: Option<usize>,
        turns: Turns,
    }

    impl Player {
        fn new(queue: impl IntoIterator<Item = Id>, playing: usize) -> Self {
            let mut player = Self {
                queue: queue.into_iter().collect(),
                playing: Some(playing),
                turns: Turns::default(),
            };
            player.tell();
            player
        }

        fn tell(&mut self) {
            self.turns.told(self.queue.clone(), self.playing);
        }

        fn shift(&mut self, from: usize, to: usize) {
            let playing = self.playing.map(|i| self.queue[i]);
            let id = self.queue.remove(from);
            self.queue.insert(to, id);
            self.playing = playing.and_then(|p| self.queue.iter().position(|id| *id == p));
        }

        /// At the end, then where it goes: as the app has to.
        fn add(&mut self, guest: &str, track: Id) -> Result<(), Refused> {
            self.turns.check(guest, track)?;
            let expected = self.turns.next_place(guest);
            self.turns.expect([Asked {
                guest: guest.into(),
                track,
            }]);
            self.queue.push(track);
            self.tell();
            if let Some((from, to)) = self.turns.settle(guest, track) {
                self.shift(from, to);
                self.tell();
                assert_eq!(self.turns.settle(guest, track), None);
            }
            assert_eq!(self.turns.index(guest, track), Some(expected));
            Ok(())
        }

        fn go_to(&mut self, index: usize) {
            self.playing = Some(index);
            self.tell();
        }

        /// The queue with who asked: "1 a10 b20 2".
        fn show(&self) -> String {
            let asked: HashMap<_, _> = self.turns.asked().into_iter().collect();
            let show = |(index, id): (usize, &Id)| {
                let guest = asked.get(&index).map_or("", String::as_str);
                format!("{guest}{id}")
            };
            let shown: Vec<_> = self.queue.iter().enumerate().map(show).collect();
            shown.join(" ")
        }
    }

    #[test]
    fn guests_take_turns_before_the_rest_of_the_queue() {
        let mut p = Player::new(1..=4, 1);
        for track in [10, 11, 12] {
            p.add("a", track).unwrap();
        }
        assert_eq!(p.show(), "1 2 a10 a11 a12 3 4");
        p.add("b", 20).unwrap();
        p.add("b", 21).unwrap();
        p.add("c", 30).unwrap();
        assert_eq!(p.show(), "1 2 a10 b20 c30 a11 b21 a12 3 4");
        // Who is heard now waits for the others.
        p.go_to(2);
        p.add("d", 40).unwrap();
        assert_eq!(p.show(), "1 2 a10 b20 c30 d40 a11 b21 a12 3 4");
        p.go_to(6);
        assert_eq!(p.show(), "1 2 10 20 30 40 a11 b21 a12 3 4");
        p.add("d", 41).unwrap();
        p.add("a", 13).unwrap();
        assert_eq!(p.show(), "1 2 10 20 30 40 a11 b21 d41 a12 a13 3 4");
    }

    #[test]
    fn a_track_waits_once_and_a_guest_has_so_many() {
        let mut p = Player::new(1..=4, 1);
        assert_eq!(p.add("a", 2), Err(Refused::Playing));
        assert_eq!(p.add("a", 4), Err(Refused::Waiting));
        p.add("a", 1).unwrap();
        assert_eq!(p.show(), "1 2 a1 3 4", "played, it can come again");
        assert_eq!(p.add("b", 1), Err(Refused::Waiting));
        for track in 0..WAITING as Id - 1 {
            p.add("a", 10 + track).unwrap();
        }
        assert_eq!(p.add("a", 20), Err(Refused::Full));
        p.add("b", 20).unwrap();
        // One is heard: there is room for another.
        p.go_to(2);
        p.add("a", 21).unwrap();
        assert_eq!(p.add("a", 22), Err(Refused::Full));
    }

    #[test]
    fn the_marks_follow_what_the_owner_does() {
        let mut p = Player::new(1..=4, 0);
        for (guest, track) in [("a", 10), ("b", 20), ("a", 11)] {
            p.add(guest, track).unwrap();
        }
        assert_eq!(p.show(), "1 a10 b20 a11 2 3 4");
        // "Play next", one of them again.
        p.queue.splice(1..1, [9, 20]);
        p.tell();
        assert_eq!(p.show(), "1 9 20 a10 b20 a11 2 3 4");
        p.add("c", 30).unwrap();
        assert_eq!(p.show(), "1 9 20 a10 b20 c30 a11 2 3 4");
        p.queue.remove(2);
        p.tell();
        assert_eq!(p.show(), "1 9 a10 b20 c30 a11 2 3 4");
        // Moved to the end by hand: the next ones do not follow it there.
        p.turns.moved(3);
        p.shift(3, 8);
        p.tell();
        assert_eq!(p.show(), "1 9 a10 c30 a11 2 3 4 b20");
        p.add("d", 40).unwrap();
        assert_eq!(p.show(), "1 9 a10 c30 d40 a11 2 3 4 b20");
        assert_eq!(p.turns.take_back("b", 20), Some(9));
        assert_eq!(p.turns.take_back("a", 20), None, "not theirs");
        assert_eq!(p.turns.all_of("a"), [5, 2]);
        // The rest is taken out.
        p.queue.truncate(1);
        p.tell();
        assert_eq!(p.show(), "1");
        p.add("a", 10).unwrap();
        assert_eq!(p.show(), "1 a10");
    }

    #[test]
    fn a_copy_that_leaves_is_the_owners() {
        let mut p = Player::new([1, 2], 0);
        p.add("a", 10).unwrap();
        p.queue = vec![1, 3, 10, 4, 10, 5];
        p.tell();
        assert_eq!(p.show(), "1 3 a10 4 10 5");
        p.queue = vec![1, 5, 10, 3];
        p.tell();
        assert_eq!(p.show(), "1 5 a10 3");
    }

    #[test]
    fn a_shuffled_queue_is_put_in_order_again() {
        let mut p = Player::new(1..=6, 0);
        for (guest, track) in [("a", 10), ("b", 20), ("a", 11)] {
            p.add(guest, track).unwrap();
        }
        let before = p.turns.list();
        p.queue = vec![1, 4, 11, 2, 20, 6, 5, 10, 3];
        p.tell();
        assert_eq!(p.show(), "1 4 a11 2 b20 6 5 a10 3");
        for (from, to) in p.turns.gather(&before) {
            p.shift(from, to);
            p.tell();
        }
        assert_eq!(p.show(), "1 a10 b20 a11 4 2 6 5 3");
        assert!(p.turns.gather(&before).is_empty());
    }

    #[test]
    fn a_track_left_behind_while_it_was_placed_comes_next() {
        let mut p = Player::new(1..=3, 0);
        let asked = Asked {
            guest: "a".into(),
            track: 10,
        };
        p.turns.expect([asked.clone()]);
        p.queue.push(10);
        p.tell();
        assert_eq!(p.turns.settle("a", 10), Some((3, 1)));
        // The next track starts just before the move.
        p.playing = Some(1);
        p.shift(3, 1);
        p.tell();
        assert_eq!((p.playing, p.show().as_str()), (Some(2), "1 a10 2 3"));
        let (from, to) = p.turns.settle("a", 10).unwrap();
        p.shift(from, to);
        p.tell();
        assert_eq!(p.turns.settle("a", 10), None);
        assert_eq!((p.playing, p.show().as_str()), (Some(1), "1 2 a10 3"));
        p.go_to(3);
        assert_eq!(p.show(), "1 2 10 3");
        // A track that the player does not take is not looked for ever after.
        p.turns.expect([asked]);
        p.tell();
        assert!(p.turns.expecting(), "it may only be late");
        p.turns.give_up();
        p.queue.push(10);
        p.tell();
        assert_eq!(p.show(), "1 2 10 3 10");
    }

    #[test]
    fn an_empty_queue_takes_guests_too() {
        let mut p = Player::default();
        p.add("a", 10).unwrap();
        p.add("b", 20).unwrap();
        assert_eq!(p.show(), "a10 b20");
        p.go_to(1);
        assert_eq!(p.show(), "10 b20");
        // Stopped after the last one.
        p.playing = None;
        p.tell();
        assert_eq!(p.show(), "10 20");
    }
}
