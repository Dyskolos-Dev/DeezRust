//! The file of the paired phones, and its copy: what is needed to never lose a phone that nobody
//! removed.
//!
//! Each save goes to the copy (`.bak`) first, then to the file. One that is damaged is put aside
//! (`.damaged`), and the copy stands in. One that cannot be read for now, held by an antivirus or
//! a tool that syncs folders, is not written over: what changes meanwhile goes to the copy alone,
//! with what it changed, and both are put together once the file can be read.
use crate::crypto::Bytes32;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The secrets of a phone besides its first two: past this, the one not used for longest goes.
const MORE_KEYS: usize = 8;
/// Tries to read, when there is no copy to go on with.
const TRIES: u32 = 6;
const BETWEEN_TRIES: Duration = Duration::from_millis(150);

/// A phone, as the file keeps it. What 1.3.0 wrote must always be read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub paired_at: u64,
    #[serde(default)]
    pub last_seen: u64,
    /// SHA-256 of its secret.
    pub hash: String,
    /// The same for the home screen, which has a storage of its own on an iPhone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_hash: Option<String>,
    /// Its other secrets, the last used at the end: a browser keeps one for each address it
    /// knows us by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Key>,
    /// What a newer version wrote, given back as it was.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// A secret, and the phone's id at the time it was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub id: String,
    pub hash: String,
}

impl Record {
    pub fn new(id: String, name: String, now: u64, hash: &Bytes32) -> Self {
        Self {
            id,
            name,
            paired_at: now,
            last_seen: now,
            hash: crate::crypto::hex(hash),
            home_hash: None,
            more: Vec::new(),
            rest: Map::new(),
        }
    }

    /// Each id this phone may give, with the hash of the secret that goes with it.
    pub fn keys(&self) -> impl Iterator<Item = (&str, &str)> {
        let first = [Some(&self.hash), self.home_hash.as_ref()];
        let first = first.into_iter().flatten();
        let more = self.more.iter().map(|k| (k.id.as_str(), k.hash.as_str()));
        first.map(|h| (self.id.as_str(), h.as_str())).chain(more)
    }

    /// Whether this phone goes, or went, by `id`.
    pub fn is(&self, id: &str) -> bool {
        self.id == id || self.more.iter().any(|k| k.id == id)
    }

    pub fn add_key(&mut self, id: String, hash: String) {
        self.more.push(Key { id, hash });
        let excess = self.more.len().saturating_sub(MORE_KEYS);
        self.more.drain(..excess);
    }

    /// The secret `hash` was just used: it is the last to go.
    pub fn used(&mut self, hash: &str) {
        if let Some(index) = self.more.iter().position(|k| k.hash == hash) {
            let key = self.more.remove(index);
            self.more.push(key);
        }
    }

    /// `old` was the same phone: what it holds opens this one from now on.
    pub fn absorb(&mut self, old: Record) {
        let own = std::mem::replace(&mut self.more, old.more);
        for hash in [Some(old.hash), old.home_hash].into_iter().flatten() {
            self.add_key(old.id.clone(), hash);
        }
        for Key { id, hash } in own {
            self.add_key(id, hash);
        }
    }
}

/// What the file holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct File {
    pub devices: Vec<Record>,
    /// Phones that this version cannot read: kept as they are.
    strange: Vec<Value>,
    /// Goes up with each save. None in a file written by 1.3.0.
    revision: Option<u64>,
    /// The name this computer goes by on the network.
    pub host: Option<String>,
    /// While the file could not be read: the phones added or changed, and the ones removed.
    pub touched: BTreeSet<String>,
    pub removed: BTreeSet<String>,
    rest: Map<String, Value>,
}

impl File {
    /// None when it is damaged.
    fn read(bytes: &[u8]) -> Option<Self> {
        let Ok(Value::Object(mut fields)) = serde_json::from_slice(bytes) else {
            return None;
        };
        let Some(Value::Array(records)) = fields.remove("devices") else {
            return None;
        };
        let mut file = File::default();
        for record in records {
            match Record::deserialize(&record) {
                Ok(record) => file.devices.push(record),
                Err(_) => file.strange.push(record),
            }
        }
        let mut ids = |name| -> BTreeSet<String> {
            let ids = fields.remove(name);
            ids.and_then(|ids| serde_json::from_value(ids).ok())
                .unwrap_or_default()
        };
        file.touched = ids("touched");
        file.removed = ids("removed");
        file.revision = fields.remove("revision").and_then(|r| r.as_u64());
        file.host = fields
            .remove("host")
            .and_then(|h| h.as_str().map(str::to_owned));
        file.rest = fields;
        Some(file)
    }

    /// What was written: the next save goes on from there.
    pub fn saved_as(&mut self, written: &File) {
        self.revision = written.revision;
    }

    fn write(&self) -> io::Result<Vec<u8>> {
        let mut fields = self.rest.clone();
        let mut devices = Vec::new();
        for record in &self.devices {
            devices.push(serde_json::to_value(record)?);
        }
        devices.extend(self.strange.iter().cloned());
        fields.insert("devices".into(), devices.into());
        if let Some(revision) = self.revision {
            fields.insert("revision".into(), revision.into());
        }
        if let Some(host) = &self.host {
            fields.insert("host".into(), host.as_str().into());
        }
        for (name, ids) in [("touched", &self.touched), ("removed", &self.removed)] {
            if !ids.is_empty() {
                fields.insert(name.into(), serde_json::to_value(ids)?);
            }
        }
        Ok(serde_json::to_vec_pretty(&fields)?)
    }

    /// What holds, of the `main` file and of `self`: its copy, with what was done without it.
    fn joined_with(self, main: File) -> File {
        // The copy is written first: an older file is one that a save did not reach.
        if main.revision.is_some_and(|r| Some(r) <= self.revision) {
            return self;
        }
        // Written by 1.3.0 (installed again for a while, or just now replaced), or before the
        // copy was lost.
        let forgetful = main.revision.is_none();
        let mut joined = main;
        joined
            .devices
            .retain(|r| !self.removed.contains(&r.id) && !self.touched.contains(&r.id));
        for ours in self.devices {
            if self.touched.contains(&ours.id) {
                joined.devices.push(ours);
            } else if forgetful {
                // It drops what it does not know.
                if let Some(record) = joined.devices.iter_mut().find(|r| r.id == ours.id) {
                    if record.more.is_empty() {
                        record.more = ours.more;
                    }
                }
            }
        }
        joined.host = joined.host.or(self.host);
        joined.revision = joined.revision.max(self.revision);
        joined
    }
}

enum Found {
    Good(File),
    Missing,
    Damaged,
    /// It is there, and cannot be read for now.
    Locked(io::Error),
}

fn look(path: &Path) -> Found {
    match std::fs::read(path) {
        Ok(bytes) => File::read(&bytes).map_or(Found::Damaged, Found::Good),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Found::Missing,
        Err(error) => Found::Locked(error),
    }
}

/// Where the phones are written.
pub struct Store {
    path: PathBuf,
    copy: PathBuf,
    /// The file could not be read: it is not written over.
    sealed: bool,
    /// The last save did not reach the disk whole: it is to do again.
    unsaved: bool,
    /// The server is gone: another one may own the file already.
    pub closed: bool,
}

impl Store {
    /// The phones kept in `path`. True with them: there were others, that could not be read.
    pub fn open(path: PathBuf) -> (Self, File, bool) {
        let copy = path.with_extension("bak");
        let mut store = Self {
            path,
            copy,
            sealed: false,
            unsaved: false,
            closed: false,
        };
        let mut main = look(&store.path);
        let mut copy = look(&store.copy);
        for _ in 1..TRIES {
            let unsure = |found: &Found| matches!(found, Found::Locked(_) | Found::Damaged);
            if matches!(copy, Found::Good(_)) || !(unsure(&main) || unsure(&copy)) {
                break;
            }
            if matches!(main, Found::Good(_)) {
                break;
            }
            // Held for a moment, or being written by someone else.
            std::thread::sleep(BETWEEN_TRIES);
            main = look(&store.path);
            copy = look(&store.copy);
        }
        let known = !matches!(copy, Found::Locked(_) | Found::Damaged);
        let copy = match copy {
            Found::Good(copy) => Some(copy),
            _ => None,
        };
        let has_copy = copy.is_some();
        let ours = copy.unwrap_or_default();
        match main {
            Found::Good(main) => {
                let same = has_copy && main == ours;
                let mut file = ours.joined_with(main);
                if !same {
                    // A copy from the first start on, and never one with a phone removed since.
                    store.write(&mut file);
                }
                (store, file, false)
            }
            Found::Missing => (store, ours, !known),
            found => {
                store.seal(found);
                (store, ours, !has_copy)
            }
        }
    }

    /// The file is not usable: out of the way if it is damaged, left alone if it is locked.
    fn seal(&mut self, found: Found) {
        self.sealed = match found {
            Found::Locked(error) => {
                tracing::warn!(%error, "the paired phones cannot be read for now");
                true
            }
            _ => {
                // Nothing of its content: it holds hashes.
                tracing::warn!("the file of the paired phones is damaged: put aside");
                std::fs::rename(&self.path, self.path.with_extension("damaged")).is_err()
            }
        };
    }

    pub fn is_sealed(&self) -> bool {
        self.sealed
    }

    pub fn is_unsaved(&self) -> bool {
        self.unsaved
    }

    /// Looks at the file again, if it could not be read: `file` with what it holds, if it can now.
    pub fn retry(&mut self, file: &File) -> Option<File> {
        if !self.sealed || self.closed {
            return None;
        }
        match look(&self.path) {
            Found::Locked(_) => None,
            Found::Good(main) => {
                tracing::info!("the paired phones can be read again");
                self.sealed = false;
                Some(file.clone().joined_with(main))
            }
            Found::Missing => {
                self.sealed = false;
                None
            }
            damaged => {
                self.seal(damaged);
                None
            }
        }
    }

    /// Writes the copy, then the file. After a failure the phones paired now keep working, and the
    /// server saves again until it is done.
    pub fn write(&mut self, file: &mut File) {
        if self.closed {
            return;
        }
        if !self.sealed {
            file.revision = Some(file.revision.unwrap_or(0) + 1);
            file.touched.clear();
            file.removed.clear();
        }
        let bytes = match file.write() {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(%error, "the paired phones could not be saved");
                return;
            }
        };
        let known = std::mem::take(&mut self.unsaved);
        let paths = [Some(&self.copy), (!self.sealed).then_some(&self.path)];
        for path in paths.into_iter().flatten() {
            if let Err(error) = write_private(path, &bytes) {
                self.unsaved = true;
                if !known {
                    tracing::warn!(%error, "the paired phones could not be saved");
                }
            }
        }
    }
}

/// Replaces `path` in one go, with a file that only this user can read.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    // One left behind would keep its own rights.
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    let mut moved = std::fs::rename(&tmp, path);
    for _ in 0..3 {
        if moved.is_ok() {
            break;
        }
        // On Windows, someone reading it is enough to refuse: it does not last.
        std::thread::sleep(Duration::from_millis(30));
        moved = std::fs::rename(&tmp, path);
    }
    if moved.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    moved
}

#[cfg(test)]
mod tests {
    use crate::crypto::{hash, hex, sign, xor, Bytes32};
    use crate::devices::{Devices, Greeting, Proof, Purpose};
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    const NONCE: Bytes32 = [7; 32];

    /// Written by DeezRust 1.3.0, byte for byte. NEVER change it, nor the proofs below: phones
    /// out there hold these secrets (the bytes 0 to 31, and 32 to 63 on the home screen).
    const FROM_1_3_0: &str = r#"{
  "devices": [
    {
      "id": "5f0c9a1be37d42688c1f6b0d9e2a7415",
      "name": "iPhone",
      "pairedAt": 1798680000,
      "lastSeen": 1798683600,
      "hash": "630dcd2966c4336691125448bbb25b4ff412a49c732db2c8abc1b8581bd710dd",
      "homeHash": "72dbb7336c76780023f83da4c355f2eeea85733b13d3477697917790c1229084"
    },
    {
      "id": "00112233445566778899aabbccddeeff",
      "name": "Android · Chrome",
      "pairedAt": 1798680500,
      "lastSeen": 1798680500,
      "hash": "72dbb7336c76780023f83da4c355f2eeea85733b13d3477697917790c1229084"
    }
  ]
}"#;
    const IPHONE: &str = "5f0c9a1be37d42688c1f6b0d9e2a7415";
    const ANDROID: &str = "00112233445566778899aabbccddeeff";
    /// What these phones answer to `NONCE`.
    const PROOF: &str = "cf3f69a452dac8bc1fc07b07bb4d4383d9c31c510cb563a1496b0b8523d92277";
    const HOME_PROOF: &str = "92984ecc81ad829506f205e2ade5df11e7b16b9a704049c77770642d3b4d5c37";

    struct Place {
        _dir: tempfile::TempDir,
        file: PathBuf,
        copy: PathBuf,
    }

    fn place() -> Place {
        let dir = tempfile::tempdir().unwrap();
        Place {
            file: dir.path().join("paired-phones.json"),
            copy: dir.path().join("paired-phones.bak"),
            _dir: dir,
        }
    }

    fn hello(devices: &Devices, device: &str, proof: &str) -> Greeting {
        let (device, proof) = (device.into(), proof.into());
        devices.hello(&Proof { device, proof }, &NONCE)
    }

    fn is_in(devices: &Devices, device: &str, proof: &str) -> bool {
        matches!(hello(devices, device, proof), Greeting::In(_))
    }

    /// A new phone: its id, and what it answers to `NONCE`.
    fn pair(devices: &Devices, purpose: Option<Purpose>) -> (String, String) {
        let now = Instant::now();
        let here = std::net::Ipv4Addr::LOCALHOST.into();
        let code = match purpose {
            None => devices.invite(now).unwrap().0,
            Some(purpose) => devices.invite_again(purpose, here, now).unwrap(),
        };
        let proof = hex(&sign(code.as_bytes(), "pair", &NONCE));
        let paired = devices.pair(&proof, &NONCE, "iPhone", None, here, now);
        let paired = paired.unwrap().unwrap();
        let secret = xor(
            paired.hidden_secret,
            sign(code.as_bytes(), "secret", &NONCE),
        );
        let proof = xor(secret, sign(&hash(&secret), "hello", &NONCE));
        devices.save();
        (paired.admitted.device, hex(&proof))
    }

    fn ids(devices: &Devices) -> Vec<String> {
        devices.list().into_iter().map(|d| d.id).collect()
    }

    fn read(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Makes the file impossible to read, or to replace, on every system and for every user.
    fn lock(path: &Path) {
        let _ = std::fs::remove_file(path);
        std::fs::create_dir(path).unwrap();
        std::fs::write(path.join("in the way"), "").unwrap();
    }

    fn unlock(path: &Path, content: &[u8]) {
        std::fs::remove_dir_all(path).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn phones_paired_with_1_3_0_come_in_for_ever() {
        let place = place();
        std::fs::write(&place.file, FROM_1_3_0).unwrap();
        // The second time, from what this version wrote.
        for _ in 0..2 {
            let devices = Devices::load(place.file.clone());
            let phone = &devices.list()[0];
            assert_eq!(
                (phone.name.as_str(), phone.paired_at),
                ("iPhone", 1798680000)
            );
            assert!(is_in(&devices, IPHONE, PROOF));
            assert!(is_in(&devices, IPHONE, HOME_PROOF));
            assert!(is_in(&devices, ANDROID, HOME_PROOF));
            assert!(!is_in(&devices, ANDROID, PROOF));
            devices.close();
        }
        // And 1.3.0, installed again, finds what it needs.
        let written = read(&place.file);
        let old: Value = serde_json::from_str(FROM_1_3_0).unwrap();
        for (new, old) in [0, 1].map(|i| (&written["devices"][i], &old["devices"][i])) {
            for name in ["id", "name", "pairedAt", "hash", "homeHash"] {
                assert_eq!(new[name], old[name]);
            }
        }
    }

    #[test]
    fn a_file_from_a_newer_version_keeps_its_phones_and_the_rest() {
        let place = place();
        let mut newer: Value = serde_json::from_str(FROM_1_3_0).unwrap();
        newer["devices"][0]["colour"] = json!({"r": 1});
        let strange = json!({"id": 3, "keys": ["of", "another", "kind"]});
        newer["devices"]
            .as_array_mut()
            .unwrap()
            .push(strange.clone());
        newer["format"] = json!(9);
        newer["revision"] = json!(12);
        std::fs::write(&place.file, newer.to_string()).unwrap();

        let devices = Devices::load(place.file.clone());
        assert_eq!(ids(&devices), [IPHONE, ANDROID]);
        assert!(is_in(&devices, IPHONE, PROOF));
        devices.remove(ANDROID);
        let written = read(&place.file);
        assert_eq!(written["devices"][0]["colour"], json!({"r": 1}));
        assert_eq!(written["devices"][1], strange);
        assert_eq!(written["format"], 9);
        assert!(written["revision"].as_u64() > Some(12));
    }

    #[test]
    fn a_damaged_file_is_put_aside_and_the_copy_used() {
        for damaged in ["", "{\"devices\": [", "\u{0}\u{0}\u{0}"] {
            let place = place();
            std::fs::write(&place.file, FROM_1_3_0).unwrap();
            let host = Devices::load(place.file.clone()).host();
            Devices::load(place.file.clone()).close();
            std::fs::write(&place.file, damaged).unwrap();
            let devices = Devices::load(place.file.clone());
            assert!(is_in(&devices, IPHONE, PROOF));
            assert!(host.is_some() && devices.host().is_some());
            devices.save();
            assert_eq!(read(&place.file)["devices"].as_array().unwrap().len(), 2);
            let aside = place.file.with_extension("damaged");
            assert_eq!(std::fs::read_to_string(aside).unwrap(), damaged);
        }
    }

    /// Without a copy, nothing can be done for the phones; but none is told that it was removed.
    #[test]
    fn a_damaged_file_does_not_mean_that_phones_were_removed() {
        let place = place();
        std::fs::write(&place.file, &FROM_1_3_0[..200]).unwrap();
        let devices = Devices::load(place.file.clone());
        assert!(matches!(hello(&devices, IPHONE, PROOF), Greeting::NotNow));
        // One that is paired now and removed is.
        let (phone, proof) = pair(&devices, None);
        assert!(devices.remove(&phone));
        assert!(matches!(hello(&devices, &phone, &proof), Greeting::Unknown));
        // It is still there for who can repair it.
        let aside = std::fs::read_to_string(place.file.with_extension("damaged"));
        assert_eq!(aside.unwrap(), FROM_1_3_0[..200]);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_written_over() {
        let place = place();
        lock(&place.file);
        let devices = Devices::load(place.file.clone());
        assert!(devices.is_sealed() && devices.list().is_empty());
        assert!(matches!(hello(&devices, IPHONE, PROOF), Greeting::NotNow));
        assert_eq!(devices.host(), None, "it may be in the file");
        // Life goes on meanwhile.
        let (new, new_proof) = pair(&devices, None);
        assert!(!devices.recover());
        assert!(place.file.is_dir());

        unlock(&place.file, FROM_1_3_0.as_bytes());
        assert!(devices.recover() && !devices.is_sealed());
        assert_eq!(read(&place.file)["host"], devices.host().unwrap());
        assert_eq!(ids(&devices), [IPHONE, ANDROID, &new]);
        assert!(is_in(&devices, IPHONE, PROOF));
        assert!(is_in(&devices, &new, &new_proof));
        assert_eq!(read(&place.file)["devices"].as_array().unwrap().len(), 3);
        assert!(matches!(
            hello(&devices, "someone", PROOF),
            Greeting::Unknown
        ));
    }

    /// A full disk, or a folder that is held for longer than a moment.
    #[test]
    fn a_save_that_failed_is_done_again() {
        let place = place();
        let devices = Devices::load(place.file.clone());
        let (first, _) = pair(&devices, None);
        lock(&place.file);
        lock(&place.copy);
        let (home, proof) = pair(&devices, Some(Purpose::Home(first)));
        assert!(!devices.recover());

        std::fs::remove_dir_all(&place.file).unwrap();
        std::fs::remove_dir_all(&place.copy).unwrap();
        assert!(devices.recover());
        assert_eq!(read(&place.file), read(&place.copy));
        // Killed here: nothing is written on the way out.
        assert!(is_in(&Devices::load(place.file.clone()), &home, &proof));
        // And nothing is written without a reason.
        let written = read(&place.file);
        assert!(devices.recover());
        assert_eq!(read(&place.file), written);
    }

    /// The same, when DeezRust is closed before the file can be read.
    #[test]
    fn what_was_done_without_the_file_is_put_together_later() {
        let place = place();
        lock(&place.file);
        let devices = Devices::load(place.file.clone());
        let (new, _) = pair(&devices, None);
        let (gone, _) = pair(&devices, None);
        devices.remove(&gone);
        devices.close();
        unlock(&place.file, FROM_1_3_0.as_bytes());
        let devices = Devices::load(place.file.clone());
        assert_eq!(ids(&devices), [IPHONE, ANDROID, &new]);
    }

    #[test]
    fn with_a_copy_a_locked_file_changes_nothing() {
        let place = place();
        std::fs::write(&place.file, FROM_1_3_0).unwrap();
        let devices = Devices::load(place.file.clone());
        devices.close();
        let host = devices.host();
        let last = std::fs::read(&place.file).unwrap();
        lock(&place.file);

        let devices = Devices::load(place.file.clone());
        assert_eq!(devices.host(), host);
        assert!(is_in(&devices, IPHONE, PROOF));
        // Unlike before, this one was not lost: it is unknown, and is told so.
        assert!(matches!(
            hello(&devices, "someone", PROOF),
            Greeting::Unknown
        ));
        // Removed while the file still says otherwise: it stays removed, now and later.
        assert!(devices.remove(ANDROID));
        let (new, _) = pair(&devices, None);
        devices.close();
        unlock(&place.file, &last);
        let devices = Devices::load(place.file.clone());
        assert_eq!(ids(&devices), [IPHONE, &new]);
        assert_eq!(devices.host(), host);
    }

    #[test]
    fn a_removal_holds_when_the_file_could_not_be_replaced() {
        let place = place();
        std::fs::write(&place.file, FROM_1_3_0).unwrap();
        let devices = Devices::load(place.file.clone());
        let before = std::fs::read(&place.file).unwrap();
        devices.remove(ANDROID);
        // As if the save had only reached the copy.
        std::fs::write(&place.file, before).unwrap();
        assert_eq!(ids(&Devices::load(place.file.clone())), [IPHONE]);
        // And the copy alone, damaged or gone, brings nobody back either.
        std::fs::write(&place.copy, "{").unwrap();
        assert_eq!(ids(&Devices::load(place.file.clone())), [IPHONE]);
        std::fs::remove_file(&place.file).unwrap();
        assert_eq!(ids(&Devices::load(place.file.clone())), [IPHONE]);
    }

    /// 1.3.0 writes back only what it knows of.
    #[test]
    fn going_through_1_3_0_again_loses_neither_the_name_nor_the_secrets() {
        let place = place();
        std::fs::write(&place.file, FROM_1_3_0).unwrap();
        let devices = Devices::load(place.file.clone());
        let (_, named) = pair(&devices, Some(Purpose::Name(IPHONE.into())));
        devices.close();
        // It was used to remove the other phone.
        let mut old: Value = serde_json::from_str(FROM_1_3_0).unwrap();
        old["devices"].as_array_mut().unwrap().remove(1);
        std::fs::write(&place.file, old.to_string()).unwrap();
        let again = Devices::load(place.file.clone());
        assert_eq!(ids(&again), [IPHONE]);
        assert!(is_in(&again, IPHONE, &named));
        assert_eq!(again.host(), devices.host());
    }
}
