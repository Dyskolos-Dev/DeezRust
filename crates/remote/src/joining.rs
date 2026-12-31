//! An icon of the home screen that has no way in asks for one, and the person says yes in the
//! browser of the same phone, which is paired.
//!
//! An iPhone gives its icons a storage of their own, without our secret. The icon is meant to come
//! with a code in its address; when it does not, this is the way out. Both show the same number,
//! drawn from a key that only they have in common (see [`crate::crypto`]).
//!
//! The question is only ever asked on a phone at the *same address* as the icon: nobody else on
//! the network can bother the person with it. One icon at a time for each address, so many in a
//! while, and after two refusals, none for a time.
use crate::crypto::{self, Bytes32};
use std::io;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// How long an icon that is no longer there is waited for: the time to go to the browser and back.
const AWAY: Duration = Duration::from_secs(300);
/// The icons that ask, all addresses together.
const ASKING: usize = 16;
/// The new questions of one address, in `WHILE`.
const QUESTIONS: usize = 8;
const REFUSALS: usize = 2;
const WHILE: Duration = Duration::from_secs(600);

struct Ask {
    peer: IpAddr,
    /// The icon's half of the key, which stands for it.
    theirs: Bytes32,
    ours: Bytes32,
    key: Bytes32,
    /// The connection that waits for the answer: the last one.
    turn: u64,
    seen: Instant,
    /// The phone it was accepted on.
    accepted: Option<String>,
}

#[derive(Default)]
struct Inner {
    asks: Vec<Ask>,
    last_turn: u64,
    /// What each address did lately, and whether it was a refusal.
    past: Vec<(IpAddr, Instant, bool)>,
}

#[derive(Default)]
pub struct Joining {
    inner: Mutex<Inner>,
    changes: watch::Sender<()>,
}

/// An icon that waits for its answer.
#[derive(Debug, Clone)]
pub struct Waiting {
    /// Our half of the key.
    pub ours: Bytes32,
    pub key: Bytes32,
    turn: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    NotYet,
    /// On this phone.
    Accepted(String),
    /// Refused, or replaced by another one.
    Declined,
}

impl Joining {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hears of every question and answer.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    /// The icon that holds the other half of `theirs` asks to join, or comes back for the answer.
    /// None when it may not.
    pub fn ask(&self, peer: IpAddr, theirs: &Bytes32, now: Instant) -> io::Result<Option<Waiting>> {
        let mut inner = self.inner();
        inner.forget(now);
        inner.last_turn += 1;
        let turn = inner.last_turn;
        let known = |a: &&mut Ask| a.peer == peer && a.theirs == *theirs;
        if let Some(ask) = inner.asks.iter_mut().find(known) {
            (ask.turn, ask.seen) = (turn, now);
            let (ours, key) = (ask.ours, ask.key);
            drop(inner);
            // The connection before this one has nothing left to wait for.
            self.changes.send_replace(());
            return Ok(Some(Waiting { ours, key, turn }));
        }
        let past = |refused| {
            let mine = |p: &&(IpAddr, Instant, bool)| p.0 == peer && p.2 == refused;
            inner.past.iter().filter(mine).count()
        };
        if past(false) >= QUESTIONS || past(true) >= REFUSALS {
            return Ok(None);
        }
        inner.asks.retain(|a| a.peer != peer);
        if inner.asks.len() >= ASKING {
            return Ok(None);
        }
        let Some((key, ours)) = crypto::agree(theirs)? else {
            return Ok(None);
        };
        inner.past.push((peer, now, false));
        inner.asks.push(Ask {
            peer,
            theirs: *theirs,
            ours,
            key,
            turn,
            seen: now,
            accepted: None,
        });
        drop(inner);
        self.changes.send_replace(());
        Ok(Some(Waiting { ours, key, turn }))
    }

    /// Where `waiting` stands. It is still there.
    pub fn outcome(&self, waiting: &Waiting, now: Instant) -> Outcome {
        let mut inner = self.inner();
        let Some(ask) = inner.asks.iter_mut().find(|a| a.turn == waiting.turn) else {
            return Outcome::Declined;
        };
        ask.seen = now;
        match &ask.accepted {
            Some(device) => Outcome::Accepted(device.clone()),
            None => Outcome::NotYet,
        }
    }

    /// What a phone at `peer` has to be asked: which icon, and the key its number comes from.
    pub fn question(&self, peer: IpAddr, now: Instant) -> Option<(String, Bytes32)> {
        let mut inner = self.inner();
        inner.forget(now);
        let asks = |a: &&Ask| a.peer == peer && a.accepted.is_none();
        let ask = inner.asks.iter().find(asks)?;
        Some((crypto::hex(&ask.theirs), ask.key))
    }

    /// The person said `yes`, or no, on the paired phone `device` at the address `peer`.
    pub fn settle(&self, peer: IpAddr, id: &str, device: &str, yes: bool, now: Instant) {
        let mut inner = self.inner();
        inner.forget(now);
        let named = |a: &Ask| a.peer == peer && crypto::hex(&a.theirs) == id;
        let waits = |a: &Ask| named(a) && a.accepted.is_none();
        let Some(index) = inner.asks.iter().position(waits) else {
            return;
        };
        if yes {
            // The time to go back to the icon.
            inner.asks[index].seen = now;
            inner.asks[index].accepted = Some(device.to_owned());
        } else {
            inner.asks.swap_remove(index);
            inner.past.push((peer, now, true));
        }
        drop(inner);
        self.changes.send_replace(());
    }

    /// The icon at `peer` is in.
    pub fn done(&self, peer: IpAddr) {
        self.inner()
            .asks
            .retain(|a| a.peer != peer || a.accepted.is_none());
    }
}

impl Inner {
    fn forget(&mut self, now: Instant) {
        let lately = |at: Instant, time| now.saturating_duration_since(at) < time;
        self.asks.retain(|a| lately(a.seen, AWAY));
        self.past.retain(|(_, at, _)| lately(*at, WHILE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 30));
    const STRANGER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 66));

    /// The half of an icon: any bytes will do, as far as this side knows.
    fn half() -> Bytes32 {
        crypto::random().unwrap()
    }

    fn ask(joining: &Joining, peer: IpAddr, theirs: &Bytes32, now: Instant) -> Option<Waiting> {
        joining.ask(peer, theirs, now).unwrap()
    }

    #[test]
    fn an_icon_is_accepted_on_its_own_phone_only() {
        let (joining, now, theirs) = (Joining::default(), Instant::now(), half());
        let waiting = ask(&joining, PHONE, &theirs, now).unwrap();
        assert_eq!(joining.outcome(&waiting, now), Outcome::NotYet);
        // Another phone is not asked, and its answer is worth nothing.
        assert!(joining.question(STRANGER, now).is_none());
        let (id, key) = joining.question(PHONE, now).unwrap();
        assert_eq!(key, waiting.key);
        joining.settle(STRANGER, &id, "other", true, now);
        assert_eq!(joining.outcome(&waiting, now), Outcome::NotYet);
        joining.settle(PHONE, "nonsense", "phone", true, now);
        assert_eq!(joining.outcome(&waiting, now), Outcome::NotYet);
        joining.settle(PHONE, &id, "phone", true, now);
        let accepted = Outcome::Accepted("phone".into());
        assert_eq!(joining.outcome(&waiting, now), accepted);
        assert!(joining.question(PHONE, now).is_none());
        // It was asleep, and comes back for its answer: with the same key.
        let later = now + AWAY - Duration::from_secs(1);
        let again = ask(&joining, PHONE, &theirs, later).unwrap();
        assert_eq!((again.key, again.ours), (waiting.key, waiting.ours));
        assert_eq!(joining.outcome(&again, later), accepted);
        // The connection it left waits no longer.
        assert_eq!(joining.outcome(&waiting, later), Outcome::Declined);
        joining.done(PHONE);
        assert_eq!(joining.outcome(&again, later), Outcome::Declined);
    }

    #[test]
    fn a_question_does_not_outlive_its_icon() {
        let (joining, now) = (Joining::default(), Instant::now());
        let waiting = ask(&joining, PHONE, &half(), now).unwrap();
        let later = now + AWAY - Duration::from_secs(1);
        assert_eq!(joining.outcome(&waiting, later), Outcome::NotYet);
        assert!(joining.question(PHONE, now + AWAY).is_some(), "still there");
        assert!(joining.question(PHONE, later + AWAY).is_none());
        // The last one asked is the one on the screen.
        let first = ask(&joining, PHONE, &half(), later).unwrap();
        let second = ask(&joining, PHONE, &half(), later).unwrap();
        assert_eq!(joining.outcome(&first, later), Outcome::Declined);
        assert_eq!(joining.question(PHONE, later).unwrap().1, second.key);
    }

    #[test]
    fn nobody_can_insist() {
        let (joining, now) = (Joining::default(), Instant::now());
        for _ in 0..REFUSALS {
            let waiting = ask(&joining, PHONE, &half(), now).unwrap();
            let (id, _) = joining.question(PHONE, now).unwrap();
            joining.settle(PHONE, &id, "phone", false, now);
            assert_eq!(joining.outcome(&waiting, now), Outcome::Declined);
        }
        assert!(ask(&joining, PHONE, &half(), now).is_none());
        // Trying numbers one after the other until the right one comes.
        let tries = |now| std::iter::from_fn(move || Some(now));
        let count = tries(now).take_while(|now| ask(&joining, STRANGER, &half(), *now).is_some());
        assert_eq!(count.take(1000).count(), QUESTIONS);
        assert!(ask(&joining, PHONE, &half(), now + WHILE).is_some());
        // Nor with many addresses.
        let joining = Joining::default();
        let addresses = (0..=255).map(|n| IpAddr::from([10, 0, 0, n]));
        let taken = addresses.filter(|ip| ask(&joining, *ip, &half(), now).is_some());
        assert_eq!(taken.count(), ASKING);
    }
}
