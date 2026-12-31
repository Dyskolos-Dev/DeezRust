//! A party: the guests who add tracks to the queue, and may do nothing else.
//!
//! They share one code, for as long as the party goes on. It lives here and nowhere else: neither
//! the code nor a guest is ever written to a file, or known to [`crate::devices`]. Ending the
//! party forgets them all, and so does closing DeezRust; the next one has another code.
//!
//! The proofs are those of [`crate::crypto`], signed for purposes of their own (`party`,
//! `party secret`, `party hello`): what a guest knows proves nothing where a paired phone is
//! expected, nor the other way round.
use crate::api::{Guest, Language, Party};
use crate::crypto::{hash, hex, random, random_code, same, sign, unhex, xor, Bytes32};
use crate::limits::Bucket;
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;
use tokio::sync::oneshot;

/// Guests of one party, those who left included: they may come back.
const GUESTS: usize = 60;
/// Guests from one address, who may be behind one router.
const GUESTS_EACH: usize = 12;
/// Open pages of one guest: the oldest is closed for one more. All of them together leave room
/// for the owner's phones (see [`crate::limits`]).
const PAGES: usize = 2;
const PAGES_IN_ALL: usize = 80;
const LONGEST_NAME: usize = 20;

/// What may be done at once, then per second. A search is a request to the owner's Deezer
/// account: they are counted for each guest, for each address, and for the whole party.
const SEARCHES: (f64, f64) = (8.0, 0.5);
const SEARCHES_EACH: (f64, f64) = (20.0, 1.0);
const SEARCHES_IN_ALL: (f64, f64) = (40.0, 4.0);
/// Tracks added and taken back.
const CHANGES: (f64, f64) = (10.0, 0.5);
const CHANGES_EACH: (f64, f64) = (24.0, 1.0);

fn bucket((size, per_second): (f64, f64), now: Instant) -> Bucket {
    Bucket::new(size, per_second, now)
}

/// Why a guest may not come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// No party has this code, or this guest: it ended.
    Over,
    Full,
    /// The owner sent them away.
    SentAway,
}

struct Member {
    id: String,
    name: String,
    /// The hash of their secret.
    key: Bytes32,
    from: IpAddr,
    searches: Bucket,
    changes: Bucket,
}

/// What the guests at one address did together.
struct Address {
    searches: Bucket,
    changes: Bucket,
}

struct Page {
    number: u64,
    guest: String,
    /// Dropped when the party ends, used to send the guest away.
    leave: oneshot::Sender<Leave>,
}

/// Why a guest who is in must leave. The end of the party says nothing: the sender is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    SentAway,
    /// They opened the page elsewhere.
    Replaced,
}

struct Current {
    number: u64,
    code: String,
    members: Vec<Member>,
    /// The oldest first.
    pages: Vec<Page>,
    addresses: HashMap<IpAddr, Address>,
    searches: Bucket,
    /// Who was sent away, and from where: the code they know still works for the others.
    away: HashSet<String>,
    away_from: HashSet<IpAddr>,
    joined: usize,
}

impl Current {
    fn address(&mut self, ip: IpAddr, now: Instant) -> &mut Address {
        self.addresses.entry(ip).or_insert_with(|| Address {
            searches: bucket(SEARCHES_EACH, now),
            changes: bucket(CHANGES_EACH, now),
        })
    }

    /// `wanted`, or a number for who gave none; never the name of someone else.
    fn name(&self, wanted: &str, language: Language) -> String {
        let wanted = match clean(wanted) {
            name if !name.is_empty() => name,
            _ => match language {
                Language::French => format!("Invité {}", self.joined + 1),
                Language::English => format!("Guest {}", self.joined + 1),
            },
        };
        let taken = |name: &str| {
            let name = name.to_lowercase();
            self.members.iter().any(|m| m.name.to_lowercase() == name)
        };
        let others = (2..).map(|n| format!("{wanted} {n}"));
        let mut names = std::iter::once(wanted.clone()).chain(others);
        names.find(|name| !taken(name)).unwrap_or_default()
    }

    fn open(&mut self, guest: String, number: u64) -> Result<Entered, Closed> {
        let theirs = |p: &Page| p.guest == guest;
        if self.pages.iter().filter(|p| theirs(p)).count() >= PAGES {
            if let Some(oldest) = self.pages.iter().position(theirs) {
                let _ = self.pages.remove(oldest).leave.send(Leave::Replaced);
            }
        }
        if self.pages.len() >= PAGES_IN_ALL {
            return Err(Closed::Full);
        }
        let (leave, leaving) = oneshot::channel();
        self.pages.push(Page {
            number,
            guest: guest.clone(),
            leave,
        });
        Ok(Entered {
            guest,
            page: number,
            leaving,
        })
    }
}

#[derive(Default)]
struct Inner {
    party: Option<Current>,
    parties: u64,
    pages: u64,
}

/// The party that goes on, if any.
#[derive(Default)]
pub struct Parties {
    inner: Mutex<Inner>,
}

/// A guest who came in, until they are given back to [`Parties::leave`].
#[derive(Debug)]
pub struct Entered {
    pub guest: String,
    pub page: u64,
    /// Ends with the party.
    pub leaving: oneshot::Receiver<Leave>,
}

/// What a new guest must keep to come back.
#[derive(Debug)]
pub struct Joined {
    pub entered: Entered,
    /// Their secret, that only who knows the code of the party can read.
    pub hidden_secret: Bytes32,
}

impl Parties {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a party, unless one goes on. Returns whether it did.
    pub fn start(&self, now: Instant) -> io::Result<bool> {
        let code = random_code()?;
        let mut inner = self.inner();
        if inner.party.is_some() {
            return Ok(false);
        }
        inner.parties += 1;
        inner.party = Some(Current {
            number: inner.parties,
            code,
            members: Vec::new(),
            pages: Vec::new(),
            addresses: HashMap::new(),
            searches: bucket(SEARCHES_IN_ALL, now),
            away: HashSet::new(),
            away_from: HashSet::new(),
            joined: 0,
        });
        Ok(true)
    }

    /// Ends the party: every guest is out, and nothing they know works any more.
    pub fn end(&self) -> bool {
        self.inner().party.take().is_some()
    }

    /// The number and the code of the party, for its QR code only.
    pub fn code(&self) -> Option<(u64, String)> {
        let inner = self.inner();
        let party = inner.party.as_ref()?;
        Some((party.number, party.code.clone()))
    }

    pub fn party(&self) -> Option<Party> {
        let inner = self.inner();
        let party = inner.party.as_ref()?;
        let guests = party.members.iter().map(|m| Guest {
            id: m.id.clone(),
            name: m.name.clone(),
            connected: party.pages.iter().any(|p| p.guest == m.id),
        });
        Some(Party {
            number: party.number,
            guests: guests.collect(),
        })
    }

    /// Lets in a new guest, at the address `peer`, who proves they know the code of the party.
    pub fn join(
        &self,
        proof: &str,
        nonce: &Bytes32,
        name: &str,
        language: Language,
        peer: IpAddr,
        now: Instant,
    ) -> io::Result<Result<Joined, Closed>> {
        let (secret, id) = (random::<32>()?, hex(&random::<16>()?));
        let mut inner = self.inner();
        let page = inner.pages + 1;
        let Some(party) = &mut inner.party else {
            return Ok(Err(Closed::Over));
        };
        let code = party.code.as_bytes();
        let known = unhex(proof).is_some_and(|proof| same(&sign(code, "party", nonce), &proof));
        if !known {
            return Ok(Err(Closed::Over));
        }
        if party.away_from.contains(&peer) {
            return Ok(Err(Closed::SentAway));
        }
        let near = party.members.iter().filter(|m| m.from == peer).count();
        if party.members.len() >= GUESTS || near >= GUESTS_EACH {
            return Ok(Err(Closed::Full));
        }
        let hidden_secret = xor(secret, sign(code, "party secret", nonce));
        let key = hash(&secret);
        let entered = match party.open(id.clone(), page) {
            Ok(entered) => entered,
            Err(closed) => return Ok(Err(closed)),
        };
        let name = party.name(name, language);
        party.joined += 1;
        party.members.push(Member {
            id,
            name,
            key,
            from: peer,
            searches: bucket(SEARCHES, now),
            changes: bucket(CHANGES, now),
        });
        inner.pages = page;
        Ok(Ok(Joined {
            entered,
            hidden_secret,
        }))
    }

    /// Lets in a guest who comes back, and proves they hold their secret.
    pub fn hello(&self, guest: &str, proof: &str, nonce: &Bytes32) -> Result<Entered, Closed> {
        let mut inner = self.inner();
        let page = inner.pages + 1;
        let party = inner.party.as_mut().ok_or(Closed::Over)?;
        if party.away.contains(guest) {
            return Err(Closed::SentAway);
        }
        let proof = unhex(proof).ok_or(Closed::Over)?;
        let member = party.members.iter().find(|m| m.id == guest);
        let key = member.ok_or(Closed::Over)?.key;
        let secret = xor(proof, sign(&key, "party hello", nonce));
        if !same(&hash(&secret), &key) {
            return Err(Closed::Over);
        }
        let entered = party.open(guest.to_owned(), page)?;
        inner.pages = page;
        Ok(entered)
    }

    /// The page `page` of a guest is closed.
    pub fn leave(&self, page: u64) {
        if let Some(party) = &mut self.inner().party {
            party.pages.retain(|p| p.number != page);
        }
    }

    /// Sends a guest away for the rest of the party. False when there is no such guest.
    pub fn send_away(&self, guest: &str) -> bool {
        let mut inner = self.inner();
        let Some(party) = &mut inner.party else {
            return false;
        };
        let Some(index) = party.members.iter().position(|m| m.id == guest) else {
            return false;
        };
        let member = party.members.remove(index);
        party.away.insert(member.id);
        party.away_from.insert(member.from);
        let pages = std::mem::take(&mut party.pages);
        let (theirs, others) = pages.into_iter().partition(|p| p.guest == guest);
        party.pages = others;
        let theirs: Vec<Page> = theirs;
        for page in theirs {
            let _ = page.leave.send(Leave::SentAway);
        }
        true
    }

    /// Whether a guest may search once more.
    pub fn may_search(&self, guest: &str, peer: IpAddr, now: Instant) -> bool {
        self.may(guest, peer, now, |member, address, all| {
            member.searches.take(now) && address.searches.take(now) && all.take(now)
        })
    }

    /// Whether a guest may add or take back once more.
    pub fn may_change(&self, guest: &str, peer: IpAddr, now: Instant) -> bool {
        self.may(guest, peer, now, |member, address, _| {
            member.changes.take(now) && address.changes.take(now)
        })
    }

    fn may(
        &self,
        guest: &str,
        peer: IpAddr,
        now: Instant,
        take: impl FnOnce(&mut Member, &mut Address, &mut Bucket) -> bool,
    ) -> bool {
        let mut inner = self.inner();
        let Some(party) = &mut inner.party else {
            return false;
        };
        party.address(peer, now);
        let Current {
            members,
            addresses,
            searches,
            ..
        } = party;
        let member = members.iter_mut().find(|m| m.id == guest);
        let address = addresses.get_mut(&peer);
        member
            .zip(address)
            .is_some_and(|(member, address)| take(member, address, searches))
    }
}

/// A name as everyone may see it: one short line, without the characters that hide, reorder what
/// is around them, or pile up.
fn clean(name: &str) -> String {
    let hidden = |c: char| {
        matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e000}'..='\u{f8ff}'
            | '\u{e0000}'..='\u{e0fff}')
    };
    let on_top = |c: char| {
        matches!(c,
            '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
    };
    let mut kept = String::new();
    let (mut count, mut piled) = (0, 0);
    // The end of a message as long as it may be is not looked at.
    for c in name.chars().take(20 * LONGEST_NAME) {
        let c = if c.is_whitespace() { ' ' } else { c };
        piled = if on_top(c) { piled + 1 } else { 0 };
        let space_again = c == ' ' && (kept.is_empty() || kept.ends_with(' '));
        // Two accents on one letter exist; and none stands alone.
        let too_many = piled > 2 || (piled > 0 && kept.is_empty());
        if c.is_control() || hidden(c) || space_again || too_many {
            continue;
        }
        if piled == 0 {
            if count == LONGEST_NAME {
                break;
            }
            count += 1;
        }
        kept.push(c);
    }
    kept.truncate(kept.trim_end().len());
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const HERE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 40));
    const NONCE: Bytes32 = [7; 32];

    fn at(n: u8) -> IpAddr {
        [192, 168, 1, n].into()
    }

    fn code_of(parties: &Parties) -> String {
        parties.code().map(|(_, code)| code).unwrap_or_default()
    }

    fn proof(code: &str) -> String {
        hex(&sign(code.as_bytes(), "party", &NONCE))
    }

    fn join(parties: &Parties, name: &str, from: IpAddr) -> Result<Joined, Closed> {
        let code = code_of(parties);
        let language = Language::French;
        let joined = parties.join(&proof(&code), &NONCE, name, language, from, Instant::now());
        joined.unwrap()
    }

    /// The secret that a guest finds under the code, then proves to hold.
    fn come_back(parties: &Parties, code: &str, joined: &Joined) -> Result<Entered, Closed> {
        let mask = sign(code.as_bytes(), "party secret", &NONCE);
        let secret = xor(joined.hidden_secret, mask);
        let nonce = [9; 32];
        let proof = xor(secret, sign(&hash(&secret), "party hello", &nonce));
        parties.hello(&joined.entered.guest, &hex(&proof), &nonce)
    }

    fn party() -> Parties {
        let parties = Parties::default();
        assert!(parties.start(Instant::now()).unwrap());
        parties
    }

    #[test]
    fn one_code_lets_many_in_until_the_party_ends() {
        let parties = party();
        let code = code_of(&parties);
        assert!(!parties.start(Instant::now()).unwrap(), "it goes on");
        assert_eq!(code_of(&parties), code);
        let mut lea = join(&parties, "Léa", at(1)).unwrap();
        let tom = join(&parties, "Tom", at(2)).unwrap();
        parties.leave(lea.entered.page);
        let guests = parties.party().unwrap().guests;
        let seen: Vec<_> = guests
            .iter()
            .map(|g| (g.name.as_str(), g.connected))
            .collect();
        assert_eq!(seen, [("Léa", false), ("Tom", true)]);
        // A reload.
        let mut back = come_back(&parties, &code, &lea).unwrap();
        assert_eq!(back.guest, lea.entered.guest);
        assert!(back.leaving.try_recv().is_err());

        assert!(parties.end() && !parties.end());
        assert_eq!(parties.party(), None);
        for leaving in [&mut lea.entered.leaving, &mut back.leaving] {
            assert_eq!(
                leaving.try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            );
        }
        // For good: neither the code nor the secret works for the next party.
        parties.start(Instant::now()).unwrap();
        assert_ne!(code_of(&parties), code);
        let (now, french) = (Instant::now(), Language::French);
        let again = parties.join(&proof(&code), &NONCE, "", french, HERE, now);
        assert_eq!(again.unwrap().unwrap_err(), Closed::Over);
        for guest in [&lea, &tom] {
            let back = come_back(&parties, &code, guest);
            assert_eq!(back.unwrap_err(), Closed::Over);
        }
    }

    #[test]
    fn who_is_sent_away_does_not_come_back() {
        let parties = party();
        let code = code_of(&parties);
        let mut lea = join(&parties, "Léa", at(1)).unwrap();
        let mut tom = join(&parties, "Tom", at(2)).unwrap();
        assert!(parties.send_away(&lea.entered.guest));
        assert!(!parties.send_away(&lea.entered.guest));
        assert_eq!(lea.entered.leaving.try_recv(), Ok(Leave::SentAway));
        assert!(tom.entered.leaving.try_recv().is_err());
        assert_eq!(
            come_back(&parties, &code, &lea).unwrap_err(),
            Closed::SentAway
        );
        assert_eq!(
            join(&parties, "Zoé", at(1)).unwrap_err(),
            Closed::SentAway,
            "nor under another name"
        );
        assert!(come_back(&parties, &code, &tom).is_ok());
        assert!(join(&parties, "Zoé", at(3)).is_ok());
        assert!(!parties.may_search(&lea.entered.guest, at(1), Instant::now()));
    }

    #[test]
    fn a_party_has_a_size() {
        let parties = party();
        let mut inside: Vec<_> = (0..GUESTS_EACH)
            .map(|_| join(&parties, "", at(1)).unwrap())
            .collect();
        assert_eq!(join(&parties, "", at(1)).unwrap_err(), Closed::Full);
        for n in GUESTS_EACH..GUESTS {
            inside.push(join(&parties, "", at(n as u8)).unwrap());
        }
        assert_eq!(join(&parties, "", at(200)).unwrap_err(), Closed::Full);
        // One more page closes the oldest of the same guest.
        let code = code_of(&parties);
        let _second = come_back(&parties, &code, &inside[0]).unwrap();
        let _third = come_back(&parties, &code, &inside[0]).unwrap();
        assert_eq!(inside[0].entered.leaving.try_recv(), Ok(Leave::Replaced));
        // And the owner's phones keep some room.
        let opened = inside[1..]
            .iter()
            .filter(|guest| come_back(&parties, &code, guest).is_ok())
            .count();
        assert_eq!(GUESTS + 1 + opened, PAGES_IN_ALL);
    }

    #[test]
    fn searches_and_changes_are_counted_by_guest_by_address_and_in_all() {
        let parties = party();
        let now = Instant::now();
        let guests: Vec<_> = (0..20)
            .map(|n| join(&parties, "", at(n / 4)).unwrap().entered.guest)
            .collect();
        let searches = |guest: usize, from: u8, now| {
            let may = || parties.may_search(&guests[guest], at(from), now);
            (0..100).filter(|_| may()).count() as f64
        };
        assert_eq!(searches(0, 0, now), SEARCHES.0);
        let near: f64 = (1..4).map(|guest| searches(guest, 0, now)).sum();
        assert_eq!(near, SEARCHES_EACH.0 - SEARCHES.0);
        let others: f64 = (4..20).map(|n| searches(n, n as u8 / 4, now)).sum();
        assert!(
            others <= SEARCHES_IN_ALL.0 - SEARCHES_EACH.0,
            "{others} more"
        );
        assert_eq!(searches(0, 0, now + Duration::from_secs(2)), 1.0);
        let changes = (0..100).filter(|_| parties.may_change(&guests[0], at(0), now));
        assert_eq!(changes.count() as f64, CHANGES.0);
        assert!(!parties.may_change("someone", at(0), now));
    }

    #[test]
    fn names_are_short_plain_and_told_apart() {
        let parties = party();
        let name = |wanted: &str, from| {
            join(&parties, wanted, at(from)).unwrap();
            parties.party().unwrap().guests.pop().unwrap().name
        };
        assert_eq!(name("  Léa \n\t Rose ", 1), "Léa Rose");
        assert_eq!(name("léa rose", 2), "léa rose 2");
        assert_eq!(name("", 3), "Invité 3");
        assert_eq!(name("\u{202e}\u{200b}\u{0}\u{3164}", 4), "Invité 4");
        assert_eq!(name("Invité 6", 5), "Invité 6");
        assert_eq!(name("", 6), "Invité 6 2");
        assert_eq!(name(&"é".repeat(5000), 7), "é".repeat(LONGEST_NAME));
        assert_eq!(name("<b>Tom</b>", 8), "<b>Tom</b>", "shown as text");
        let zalgo = format!("Z{}oe\u{301}", "\u{335}".repeat(40));
        assert_eq!(clean(&zalgo), "Z\u{335}\u{335}oe\u{301}");
        assert_eq!(clean("\u{301}a"), "a");
        assert_eq!(clean("山田 🎉"), "山田 🎉");
    }
}
