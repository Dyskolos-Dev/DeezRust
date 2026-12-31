//! The paired phones and the invitations: who may come in.
use crate::api::Device;
use crate::crypto::{hash, hex, random, random_code, same, sign, unhex, xor, Bytes32};
use crate::name;
use crate::store::{File, Record, Store};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::oneshot;

/// How long the QR code works.
pub const INVITATION: Duration = Duration::from_secs(120);
/// How long a phone has to put the web app on its home screen, and open it there.
pub const MOVE_IN: Duration = Duration::from_secs(600);
/// How long the web app has to open again under our name, once it saw that the name works.
pub const RENAME: Duration = Duration::from_secs(60);
/// The codes for the home screen of one phone that work at once: its page gets a new one now and
/// then, and the icon may have been made with the one before.
const HOME_CODES: usize = 3;

/// What an invitation is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    /// A new phone.
    Phone,
    /// This phone, to open the web app from its home screen.
    Home(String),
    /// This phone, to open the web app at our name rather than at our address.
    Name(String),
}

impl Purpose {
    fn device(&self) -> Option<&str> {
        match self {
            Purpose::Phone => None,
            Purpose::Home(device) | Purpose::Name(device) => Some(device),
        }
    }
}

struct Invitation {
    code: String,
    expires_at: Instant,
    purpose: Purpose,
    /// The only address it works from, if any: a phone that is in gets a code for itself.
    from: Option<IpAddr>,
}

#[derive(Default)]
struct Inner {
    file: File,
    /// Some phones could not be read: the ones we do not know may well be paired.
    lost: bool,
    /// The phones removed while `lost`.
    gone: HashSet<String>,
    /// What changed is noted, to be put together with a file that cannot be read yet.
    noting: bool,
    invitations: Vec<Invitation>,
    /// The open connections: dropping the sender of one closes it.
    connections: HashMap<u64, (String, oneshot::Sender<()>)>,
    last_connection: u64,
}

pub struct Devices {
    inner: Mutex<Inner>,
    store: Mutex<Store>,
}

/// What a phone that says who it is gets for an answer.
#[derive(Debug)]
pub enum Greeting {
    In(Admitted),
    /// It is not one of ours, or no longer.
    Unknown,
    /// It may be one of those we could not read: it must not be told that it was removed.
    NotNow,
}

/// A phone that came in, until it is given back to [`Devices::leave`].
#[derive(Debug)]
pub struct Admitted {
    pub device: String,
    pub connection: u64,
    /// The hash of the secret it holds: what is hidden under it, this phone alone can read.
    pub key: Bytes32,
    /// Ends when the phone is removed.
    pub removed: oneshot::Receiver<()>,
}

/// What a phone that was just paired must keep.
#[derive(Debug)]
pub struct Paired {
    pub admitted: Admitted,
    /// Its secret, that only who knows the code can read.
    pub hidden_secret: Bytes32,
}

/// What a phone sends to show it knows a secret.
#[derive(Debug, Clone, Deserialize)]
pub struct Proof {
    pub device: String,
    pub proof: String,
}

impl Devices {
    /// The phones kept in `path`. A file that cannot be read is not taken for an empty one.
    pub fn load(path: PathBuf) -> Self {
        let (store, mut file, lost) = Store::open(path);
        // A new name while the real one may still be read would be written over it.
        name_it(&mut file, !(lost && store.is_sealed()));
        let inner = Inner {
            file,
            lost,
            noting: store.is_sealed(),
            ..Inner::default()
        };
        Self {
            inner: Mutex::new(inner),
            store: Mutex::new(store),
        }
    }

    /// The name this computer goes by on the network, kept with the phones. None as long as it
    /// could not be read.
    pub fn host(&self) -> Option<String> {
        self.inner().file.host.clone()
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Writes the file, unless the server is gone.
    pub fn save(&self) {
        // The store first: two saves at once are written in the order of what they hold.
        let mut store = self.store();
        self.read_again(&mut store);
        let mut file = self.inner().file.clone();
        store.write(&mut file);
        self.inner().file.saved_as(&file);
    }

    /// The file could not be read yet.
    pub fn is_sealed(&self) -> bool {
        self.store().is_sealed()
    }

    /// Reads the file again if it could not be, and saves again if that failed. True when there is
    /// nothing more to do.
    pub fn recover(&self) -> bool {
        let mut store = self.store();
        let was_sealed = store.is_sealed();
        self.read_again(&mut store);
        let read = was_sealed && !store.is_sealed();
        let unsaved = store.is_unsaved();
        drop(store);
        if read || unsaved {
            self.save();
        }
        let store = self.store();
        !store.is_sealed() && !store.is_unsaved()
    }

    fn read_again(&self, store: &mut Store) {
        if !store.is_sealed() {
            return;
        }
        let mut inner = self.inner();
        if let Some(file) = store.retry(&inner.file) {
            inner.file = file;
            inner.lost = false;
            // A phone that came in on the word of the copy, and was removed since.
            let Inner {
                file, connections, ..
            } = &mut *inner;
            connections.retain(|_, (id, _)| file.devices.iter().any(|r| r.is(id)));
        }
        inner.noting = store.is_sealed();
        let new = !inner.noting;
        name_it(&mut inner.file, new);
    }

    /// Writes the file a last time.
    pub fn close(&self) {
        self.save();
        self.store().closed = true;
    }

    pub fn list(&self) -> Vec<Device> {
        self.inner().list()
    }

    /// A code for a new phone. The previous one stops working.
    pub fn invite(&self, now: Instant) -> io::Result<(String, Instant)> {
        self.new_code(Purpose::Phone, None, now, INVITATION)
    }

    /// A code for a phone that is in, at the address `from`, to come in another way as well.
    pub fn invite_again(&self, purpose: Purpose, from: IpAddr, now: Instant) -> io::Result<String> {
        let time = match purpose {
            Purpose::Home(_) => MOVE_IN,
            _ => RENAME,
        };
        Ok(self.new_code(purpose, Some(from), now, time)?.0)
    }

    fn new_code(
        &self,
        purpose: Purpose,
        from: Option<IpAddr>,
        now: Instant,
        time: Duration,
    ) -> io::Result<(String, Instant)> {
        let (code, expires_at) = (random_code()?, now + time);
        let mut inner = self.inner();
        let kept = match purpose {
            Purpose::Home(_) => HOME_CODES - 1,
            _ => 0,
        };
        let same = |i: &&Invitation| i.purpose == purpose;
        let mut extra = inner.invitations.iter().filter(same).count();
        inner.invitations.retain(|i| {
            // The oldest come first.
            let too_many = i.purpose == purpose && extra > kept;
            extra -= usize::from(too_many);
            !too_many && i.expires_at > now
        });
        inner.invitations.push(Invitation {
            code: code.clone(),
            expires_at,
            purpose,
            from,
        });
        Ok((code, expires_at))
    }

    pub fn cancel_invitation(&self) {
        let mut inner = self.inner();
        inner.invitations.retain(|i| i.purpose != Purpose::Phone);
    }

    /// Lets in a phone at the address `peer` that proves it knows the code of an invitation, which
    /// is used up. `before`
    /// is what this phone was until now, if it was paired already: both become one.
    pub fn pair(
        &self,
        proof: &str,
        nonce: &Bytes32,
        name: &str,
        before: Option<&Proof>,
        peer: IpAddr,
        now: Instant,
    ) -> io::Result<Option<Paired>> {
        let Some(proof) = unhex(proof) else {
            return Ok(None);
        };
        let (secret, id) = (random::<32>()?, hex(&random::<16>()?));
        let mut inner = self.inner();
        inner.invitations.retain(|i| i.expires_at > now);
        let known = |i: &Invitation| {
            let here = i.from.is_none_or(|from| from == peer);
            same(&sign(i.code.as_bytes(), "pair", nonce), &proof) && here
        };
        let Some(index) = inner.invitations.iter().position(known) else {
            return Ok(None);
        };
        let invitation = inner.invitations.swap_remove(index);
        let hidden_secret = xor(secret, sign(invitation.code.as_bytes(), "secret", nonce));
        let key = hash(&secret);
        let now = unix_now();
        let before = before.and_then(|p| inner.check(p, nonce)).map(|(id, _)| id);
        let device = match &invitation.purpose {
            Purpose::Phone => {
                let record = Record::new(id.clone(), name.to_owned(), now, &key);
                inner.file.devices.push(record);
                id
            }
            Purpose::Home(device) | Purpose::Name(device) => {
                let Some(record) = inner.find(device) else {
                    return Ok(None);
                };
                let id = record.id.clone();
                // None of its other ways in is closed: which ones the phone still uses, we
                // cannot tell.
                let more = match invitation.purpose {
                    Purpose::Home(_) => record.home_hash.replace(hex(&key)),
                    _ => Some(hex(&key)),
                };
                if let Some(hash) = more {
                    record.add_key(id.clone(), hash);
                }
                record.last_seen = now;
                id
            }
        };
        inner.note(&device);
        if let Some(before) = before.filter(|b| *b != device) {
            inner.merge(&before, &device);
        }
        Ok(Some(Paired {
            admitted: inner.admit(device, key),
            hidden_secret,
        }))
    }

    /// Lets in a phone that proves it knows its secret.
    pub fn hello(&self, proof: &Proof, nonce: &Bytes32) -> Greeting {
        let mut inner = self.inner();
        let Some((device, key)) = inner.check(proof, nonce) else {
            return if inner.lost && !inner.gone.contains(&proof.device) {
                Greeting::NotNow
            } else {
                Greeting::Unknown
            };
        };
        if let Some(record) = inner.find(&device) {
            record.used(&hex(&key));
        }
        inner.seen(&device);
        Greeting::In(inner.admit(device, key))
    }

    /// A connection ended.
    pub fn leave(&self, connection: u64) {
        let mut inner = self.inner();
        if let Some((device, _)) = inner.connections.remove(&connection) {
            inner.seen(&device);
        }
    }

    /// Forgets a phone, and closes its connections. False when it was not known.
    pub fn remove(&self, id: &str) -> bool {
        let removed = self.inner().remove(id);
        if removed {
            self.save();
        }
        removed
    }
}

impl Inner {
    /// The phone that sent `proof`, if it does hold its secret, and the hash of that secret.
    fn check(&self, proof: &Proof, nonce: &Bytes32) -> Option<(String, Bytes32)> {
        let sent = unhex(&proof.proof)?;
        let known = |record: &Record| {
            let keys = record.keys().filter(|(id, _)| *id == proof.device);
            keys.filter_map(|(_, hash)| unhex(hash))
                .find(|kept| same(&hash(&xor(sent, sign(kept, "hello", nonce))), kept))
                .map(|kept| (record.id.clone(), kept))
        };
        self.file.devices.iter().find_map(known)
    }

    fn find(&mut self, id: &str) -> Option<&mut Record> {
        self.file.devices.iter_mut().find(|r| r.is(id))
    }

    /// `id` changed.
    fn note(&mut self, id: &str) {
        if self.noting {
            self.file.touched.insert(id.to_owned());
        }
    }

    /// The phone `old` is `new`: one entry, that all the secrets of both open.
    fn merge(&mut self, old: &str, new: &str) {
        let Some(index) = self.file.devices.iter().position(|r| r.id == old) else {
            return;
        };
        let old = self.file.devices.remove(index);
        if self.noting {
            self.file.removed.insert(old.id.clone());
        }
        for (device, _) in self.connections.values_mut() {
            if old.is(device) {
                new.clone_into(device);
            }
        }
        if let Some(record) = self.find(new) {
            record.absorb(old);
        }
    }

    fn admit(&mut self, device: String, key: Bytes32) -> Admitted {
        let (alive, removed) = oneshot::channel();
        self.last_connection += 1;
        let connection = self.last_connection;
        self.connections.insert(connection, (device.clone(), alive));
        Admitted {
            device,
            connection,
            key,
            removed,
        }
    }

    fn seen(&mut self, device: &str) {
        if let Some(record) = self.find(device) {
            record.last_seen = unix_now();
        }
    }

    fn remove(&mut self, id: &str) -> bool {
        let Some(index) = self.file.devices.iter().position(|r| r.is(id)) else {
            return false;
        };
        let record = self.file.devices.remove(index);
        if self.noting {
            self.file.removed.insert(record.id.clone());
        }
        if self.lost {
            let ids = record.keys().map(|(id, _)| id.to_owned());
            self.gone.extend(ids);
        }
        let gone = |id: &str| record.is(id);
        self.invitations
            .retain(|i| !i.purpose.device().is_some_and(gone));
        self.connections.retain(|_, (device, _)| !gone(device));
        true
    }

    fn list(&self) -> Vec<Device> {
        let device = |r: &Record| Device {
            id: r.id.clone(),
            name: r.name.clone(),
            paired_at: r.paired_at,
            last_seen: r.last_seen,
            connected: self.connections.values().any(|(device, _)| r.is(device)),
        };
        self.file.devices.iter().map(device).collect()
    }
}

/// Checks the name in `file`; with `new`, one is made when there is none.
fn name_it(file: &mut File, new: bool) {
    let known = file.host.take().filter(|host| name::is_ours(host));
    file.host = known.or_else(|| new.then(name::random)?.ok());
}

fn unix_now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map(|d| d.as_secs()).unwrap_or_default()
}

/// "iPhone", "Android · Chrome"…: what a browser says of itself, in the user's words.
pub fn device_name(user_agent: &str) -> String {
    let has = |word| user_agent.contains(word);
    let browser = [
        ("SamsungBrowser", "Samsung Internet"),
        ("Firefox", "Firefox"),
        ("FxiOS", "Firefox"),
        ("EdgA", "Edge"),
        ("EdgiOS", "Edge"),
        ("Edg/", "Edge"),
        ("OPR/", "Opera"),
        ("CriOS", "Chrome"),
        ("Chrome", "Chrome"),
        ("Safari", "Safari"),
    ];
    let browser = browser.iter().find(|(word, _)| has(word)).map(|(_, n)| *n);
    let system = [
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        // An iPad says it is a Mac.
        ("Macintosh", "Mac / iPad"),
        ("Linux", "Linux"),
    ];
    let system = system.iter().find(|(word, _)| has(word)).map(|(_, n)| *n);
    match (system, browser) {
        // Safari goes without saying.
        (Some(system @ ("iPhone" | "iPad" | "Mac / iPad")), Some("Safari") | None) => system.into(),
        (Some(system), Some(browser)) => format!("{system} · {browser}"),
        (Some(name), None) | (None, Some(name)) => name.into(),
        (None, None) => "?".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oneshot::error::TryRecvError::Empty;

    const PHONE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 30));
    const NONCE: Bytes32 = [7; 32];

    fn devices() -> (tempfile::TempDir, Devices) {
        let dir = tempfile::tempdir().unwrap();
        let devices = Devices::load(dir.path().join("config").join("phones.json"));
        (dir, devices)
    }

    fn pair_proof(code: &str) -> String {
        hex(&sign(code.as_bytes(), "pair", &NONCE))
    }

    /// Pairs a phone with `code`: its id and secret.
    fn pair(devices: &Devices, code: &str, now: Instant) -> Option<(Admitted, Bytes32)> {
        let paired = devices.pair(&pair_proof(code), &NONCE, "iPhone", None, PHONE, now);
        let paired = paired.unwrap()?;
        let mask = sign(code.as_bytes(), "secret", &NONCE);
        Some((paired.admitted, xor(paired.hidden_secret, mask)))
    }

    fn hello_proof(device: &str, secret: &Bytes32, nonce: &Bytes32) -> Proof {
        Proof {
            device: device.into(),
            proof: hex(&xor(*secret, sign(&hash(secret), "hello", nonce))),
        }
    }

    fn comes_in(devices: &Devices, device: &str, secret: &Bytes32) -> bool {
        let greeting = devices.hello(&hello_proof(device, secret, &NONCE), &NONCE);
        matches!(greeting, Greeting::In(_))
    }

    #[test]
    fn a_code_works_once() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, expires_at) = devices.invite(now).unwrap();
        assert_eq!(expires_at - now, INVITATION);
        let (admitted, secret) = pair(&devices, &code, now).unwrap();
        assert!(pair(&devices, &code, now).is_none());
        assert!(comes_in(&devices, &admitted.device, &secret));
        assert_eq!(devices.list().len(), 1);
    }

    #[test]
    fn a_code_expires_is_replaced_and_is_cancelled() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        assert!(pair(&devices, &code, now + INVITATION).is_none());

        let (old, _) = devices.invite(now).unwrap();
        let (new, _) = devices.invite(now).unwrap();
        assert!(pair(&devices, &old, now).is_none());
        devices.cancel_invitation();
        assert!(pair(&devices, &new, now).is_none());
        assert!(devices.list().is_empty());
    }

    #[test]
    fn a_wrong_code_does_not_use_up_the_right_one() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        for wrong in ["", "0000000000000000000000000z", &code[1..]] {
            assert!(pair(&devices, wrong, now).is_none());
        }
        let garbage = devices
            .pair("nonsense", &NONCE, "", None, PHONE, now)
            .unwrap();
        assert!(garbage.is_none());
        assert!(pair(&devices, &code, now).is_some());
    }

    #[test]
    fn a_proof_is_worth_one_connection() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (admitted, secret) = pair(&devices, &code, now).unwrap();
        let proof = hello_proof(&admitted.device, &secret, &NONCE);
        let refused = |proof, nonce| matches!(devices.hello(proof, nonce), Greeting::Unknown);
        // Read on the network, and sent again to another nonce.
        assert!(refused(&proof, &[8; 32]));
        // The hash, read from the file, in place of the secret.
        let stolen = hello_proof(&admitted.device, &hash(&secret), &NONCE);
        assert!(refused(&stolen, &NONCE));
        let unknown = hello_proof("someone", &secret, &NONCE);
        assert!(refused(&unknown, &NONCE));
    }

    #[test]
    fn phones_are_remembered_without_their_secret() {
        let (dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (admitted, secret) = pair(&devices, &code, now).unwrap();
        devices.save();
        let path = dir.path().join("config").join("phones.json");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&hex(&hash(&secret))));
        assert!(!text.contains(&hex(&secret)) && !text.contains(&code));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let again = Devices::load(path.clone());
        assert!(comes_in(&again, &admitted.device, &secret));
        assert!(again.list()[0].connected);
        assert!(again.remove(&admitted.device));
        assert!(!again.remove(&admitted.device));
        assert!(Devices::load(path).list().is_empty());
    }

    #[test]
    fn a_damaged_file_lets_no_one_in() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("phones.json");
        for damaged in ["", "{", "[]", "{\"devices\": [{\"id\": 3}]}", "\u{0}\u{0}"] {
            std::fs::write(&path, damaged).unwrap();
            assert!(Devices::load(path.clone()).list().is_empty());
        }
        // A hash that is none lets no one in, and breaks nothing.
        let record = r#"{"devices":[{"id":"a","name":"x","pairedAt":1,"lastSeen":1,"hash":"é"}]}"#;
        std::fs::write(&path, record).unwrap();
        let devices = Devices::load(path);
        assert!(!comes_in(&devices, "a", &[0; 32]));
    }

    #[test]
    fn a_code_for_the_home_screen_serves_its_own_phone_only() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (admitted, _) = pair(&devices, &code, now).unwrap();
        let new = || {
            let home = Purpose::Home(admitted.device.clone());
            devices.invite_again(home, PHONE, now).unwrap()
        };
        // Its page gets a new one now and then: the icon may hold one of the last ones.
        let codes = [new(), new(), new(), new()];
        assert!(pair(&devices, &codes[0], now).is_none());
        // A link that was sent to someone else, or read in a history.
        let elsewhere = IpAddr::from([192, 168, 1, 66]);
        let proof = pair_proof(&codes[1]);
        let taken = devices.pair(&proof, &NONCE, "", None, elsewhere, now);
        assert!(taken.unwrap().is_none());
        assert!(pair(&devices, &codes[1], now).is_some());
        assert!(pair(&devices, &codes[1], now).is_none());
        assert!(pair(&devices, &codes[3], now + MOVE_IN).is_none());
        assert!(pair(&devices, &codes[3], now).is_none(), "forgotten");
    }

    #[test]
    fn a_removed_phone_is_cut_off_everywhere() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (mut admitted, secret) = pair(&devices, &code, now).unwrap();
        // Its home screen comes in with a secret of its own.
        let home = devices
            .invite_again(Purpose::Home(admitted.device.clone()), PHONE, now)
            .unwrap();
        let (mut at_home, home_secret) = pair(&devices, &home, now).unwrap();
        assert_eq!(at_home.device, admitted.device);
        assert_eq!(devices.list().len(), 1);
        for secret in [&secret, &home_secret] {
            assert!(comes_in(&devices, &admitted.device, secret));
        }

        let pending = devices
            .invite_again(Purpose::Home(admitted.device.clone()), PHONE, now)
            .unwrap();
        assert!(admitted.removed.try_recv().is_err_and(|e| e == Empty));
        assert!(devices.remove(&admitted.device));
        for connection in [&mut admitted, &mut at_home] {
            let closed = connection.removed.try_recv().unwrap_err();
            assert_eq!(closed, oneshot::error::TryRecvError::Closed);
        }
        for secret in [&secret, &home_secret] {
            assert!(!comes_in(&devices, &admitted.device, secret));
        }
        assert!(pair(&devices, &pending, now).is_none());
    }

    #[test]
    fn a_phone_paired_again_takes_its_own_place() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (mut first, secret) = pair(&devices, &code, now).unwrap();
        let home = devices.invite_again(Purpose::Home(first.device.clone()), PHONE, now);
        let (_, home_secret) = pair(&devices, &home.unwrap(), now).unwrap();

        let (code, _) = devices.invite(now).unwrap();
        let before = hello_proof(&first.device, &secret, &NONCE);
        let paired = devices.pair(
            &pair_proof(&code),
            &NONCE,
            "iPhone",
            Some(&before),
            PHONE,
            now,
        );
        let device = paired.unwrap().unwrap().admitted.device;
        assert_ne!(device, first.device);
        assert_eq!(devices.list().len(), 1);
        // Its icon on the home screen, that knows nothing of this, still works; and so does the
        // browser, had the answer been lost on its way.
        assert!(first.removed.try_recv().is_err_and(|e| e == Empty));
        for secret in [&secret, &home_secret] {
            assert!(comes_in(&devices, &first.device, secret));
        }
        assert!(devices.list()[0].connected);

        // Someone who only names it takes nothing.
        let (code, _) = devices.invite(now).unwrap();
        let liar = hello_proof(&device, &secret, &NONCE);
        let paired = devices.pair(
            &pair_proof(&code),
            &NONCE,
            "iPhone",
            Some(&liar),
            PHONE,
            now,
        );
        assert!(paired.unwrap().is_some());
        assert_eq!(devices.list().len(), 2);

        // Removed, it is by all its ways in.
        assert!(devices.remove(&device));
        for secret in [&secret, &home_secret] {
            assert!(!comes_in(&devices, &first.device, secret));
        }
        let closed = first.removed.try_recv().unwrap_err();
        assert_eq!(closed, oneshot::error::TryRecvError::Closed);
    }

    /// Scanned at the new address of this computer, where the browser knows nothing of us; then
    /// at our name, where it remembers.
    #[test]
    fn a_phone_that_moves_to_our_name_is_recognised() {
        let (dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (old, old_secret) = pair(&devices, &code, now).unwrap();
        let (code, _) = devices.invite(now).unwrap();
        let (new, secret) = pair(&devices, &code, now).unwrap();
        assert_eq!(devices.list().len(), 2);

        let code = devices.invite_again(Purpose::Name(new.device.clone()), PHONE, now);
        let before = hello_proof(&old.device, &old_secret, &NONCE);
        let proof = pair_proof(&code.unwrap());
        let paired = devices.pair(&proof, &NONCE, "iPhone", Some(&before), PHONE, now);
        assert_eq!(paired.unwrap().unwrap().admitted.device, new.device);
        assert_eq!(devices.list().len(), 1);
        devices.save();
        let devices = Devices::load(dir.path().join("config").join("phones.json"));
        assert!(comes_in(&devices, &new.device, &secret));
        assert!(comes_in(&devices, &old.device, &old_secret));
    }

    /// As many times as one likes: the file does not grow, and what is used stays.
    #[test]
    fn a_phone_has_so_many_secrets() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (phone, first) = pair(&devices, &code, now).unwrap();
        let again = || {
            let code = devices.invite_again(Purpose::Name(phone.device.clone()), PHONE, now);
            pair(&devices, &code.unwrap(), now).unwrap().1
        };
        let (used, unused) = (again(), again());
        for _ in 0..20 {
            again();
            assert!(comes_in(&devices, &phone.device, &used));
        }
        assert!(comes_in(&devices, &phone.device, &first));
        assert!(!comes_in(&devices, &phone.device, &unused));
        assert_eq!(devices.inner().file.devices[0].more.len(), 8);
    }

    #[test]
    fn a_closed_server_writes_nothing_more() {
        let (dir, devices) = devices();
        devices.close();
        let path = dir.path().join("config").join("phones.json");
        std::fs::remove_file(&path).unwrap();
        devices.save();
        assert!(!path.exists());
    }

    #[test]
    fn phones_are_named_after_their_browser() {
        let names = [
            ("Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1", "iPhone"),
            ("Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148", "iPhone"),
            ("Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/130.0 Mobile/15E148 Safari/604.1", "iPhone · Chrome"),
            ("Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36", "Android · Chrome"),
            ("Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/27.0 Chrome/125.0.0.0 Mobile Safari/537.36", "Android · Samsung Internet"),
            ("Mozilla/5.0 (Android 14; Mobile; rv:130.0) Gecko/130.0 Firefox/130.0", "Android · Firefox"),
            ("<b>curl</b>", "?"),
        ];
        for (user_agent, name) in names {
            assert_eq!(device_name(user_agent), name);
        }
    }
}
