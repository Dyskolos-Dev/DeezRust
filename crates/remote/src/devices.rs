//! The paired phones and the invitations: who may come in.
use crate::api::Device;
use crate::crypto::{hash, hex, random, random_code, same, sign, unhex, xor, Bytes32};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::oneshot;

/// How long the QR code works.
pub const INVITATION: Duration = Duration::from_secs(120);
/// How long a phone has to put the web app on its home screen, and open it there.
pub const MOVE_IN: Duration = Duration::from_secs(600);

/// A phone, as the file keeps it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    name: String,
    paired_at: u64,
    last_seen: u64,
    /// SHA-256 of its secret.
    hash: String,
    /// The same for the home screen, which has a storage of its own on an iPhone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    home_hash: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    devices: Vec<Record>,
}

struct Invitation {
    code: String,
    expires_at: Instant,
    /// The phone it was made for, to open the web app from its home screen. None: a new phone.
    device: Option<String>,
}

#[derive(Default)]
struct Inner {
    records: Vec<Record>,
    invitations: Vec<Invitation>,
    /// The open connections: dropping the sender of one closes it.
    connections: HashMap<u64, (String, oneshot::Sender<()>)>,
    last_connection: u64,
}

/// What the file is written under.
struct Disk {
    path: PathBuf,
    /// The server is gone: another one may own the file already.
    closed: bool,
}

pub struct Devices {
    inner: Mutex<Inner>,
    disk: Mutex<Disk>,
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
    /// The phones kept in `path`. Without the file, or with a damaged one, there are none.
    pub fn load(path: PathBuf) -> Self {
        let file = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                // Nothing of its content: serde's messages quote it.
                tracing::warn!("the paired phones could not be read: they must be paired again");
                File::default()
            }),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(%error, "the paired phones could not be read");
                }
                File::default()
            }
        };
        let inner = Inner {
            records: file.devices,
            ..Inner::default()
        };
        let disk = Disk {
            path,
            closed: false,
        };
        Self {
            inner: Mutex::new(inner),
            disk: Mutex::new(disk),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Writes the file, unless the server is gone. A failure is only logged: the phones paired
    /// now keep working until DeezRust closes.
    pub fn save(&self) {
        // The disk first: two saves at once are written in the order of what they hold.
        let disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        if disk.closed {
            return;
        }
        let devices = self.inner().records.clone();
        let written = serde_json::to_vec_pretty(&File { devices })
            .map_err(io::Error::other)
            .and_then(|bytes| write_private(&disk.path, &bytes));
        if let Err(error) = written {
            tracing::warn!(%error, "the paired phones could not be saved");
        }
    }

    /// Writes the file a last time.
    pub fn close(&self) {
        self.save();
        self.disk.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
    }

    pub fn list(&self) -> Vec<Device> {
        self.inner().list()
    }

    /// A code for a new phone. The previous one stops working.
    pub fn invite(&self, now: Instant) -> io::Result<(String, Instant)> {
        self.new_code(None, now + INVITATION)
    }

    /// A code for `device` to open the web app from its home screen.
    pub fn invite_home(&self, device: &str, now: Instant) -> io::Result<String> {
        let (code, _) = self.new_code(Some(device.to_owned()), now + MOVE_IN)?;
        Ok(code)
    }

    fn new_code(
        &self,
        device: Option<String>,
        expires_at: Instant,
    ) -> io::Result<(String, Instant)> {
        let code = random_code()?;
        let mut inner = self.inner();
        inner.invitations.retain(|i| i.device != device);
        inner.invitations.push(Invitation {
            code: code.clone(),
            expires_at,
            device,
        });
        Ok((code, expires_at))
    }

    pub fn cancel_invitation(&self) {
        self.inner().invitations.retain(|i| i.device.is_some());
    }

    /// Lets in a phone that proves it knows the code of an invitation, which is used up. `before`
    /// is what this phone was until now, if it was paired already: it takes its place.
    pub fn pair(
        &self,
        proof: &str,
        nonce: &Bytes32,
        name: &str,
        before: Option<&Proof>,
        now: Instant,
    ) -> io::Result<Option<Paired>> {
        let Some(proof) = unhex(proof) else {
            return Ok(None);
        };
        let (secret, id) = (random::<32>()?, hex(&random::<16>()?));
        let mut inner = self.inner();
        inner.invitations.retain(|i| i.expires_at > now);
        let known = |i: &Invitation| same(&sign(i.code.as_bytes(), "pair", nonce), &proof);
        let Some(index) = inner.invitations.iter().position(known) else {
            return Ok(None);
        };
        let invitation = inner.invitations.swap_remove(index);
        let hidden_secret = xor(secret, sign(invitation.code.as_bytes(), "secret", nonce));
        let key = hash(&secret);
        let hash = hex(&key);
        let seen = unix_now();
        let device = match invitation.device {
            Some(device) => {
                let Some(record) = inner.records.iter_mut().find(|r| r.id == device) else {
                    return Ok(None);
                };
                record.home_hash = Some(hash);
                record.last_seen = seen;
                device
            }
            None => {
                if let Some((before, _)) = before.and_then(|p| inner.check(p, nonce)) {
                    inner.remove(&before);
                }
                inner.records.push(Record {
                    id: id.clone(),
                    name: name.to_owned(),
                    paired_at: seen,
                    last_seen: seen,
                    hash,
                    home_hash: None,
                });
                id
            }
        };
        Ok(Some(Paired {
            admitted: inner.admit(device, key),
            hidden_secret,
        }))
    }

    /// Lets in a phone that proves it knows its secret.
    pub fn hello(&self, proof: &Proof, nonce: &Bytes32) -> Option<Admitted> {
        let mut inner = self.inner();
        let (device, key) = inner.check(proof, nonce)?;
        inner.seen(&device);
        Some(inner.admit(device, key))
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
        let record = self.records.iter().find(|r| r.id == proof.device)?;
        let hashes = [Some(&record.hash), record.home_hash.as_ref()];
        hashes
            .into_iter()
            .flatten()
            .filter_map(|h| unhex(h))
            .find(|kept| same(&hash(&xor(sent, sign(kept, "hello", nonce))), kept))
            .map(|kept| (record.id.clone(), kept))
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
        if let Some(record) = self.records.iter_mut().find(|r| r.id == device) {
            record.last_seen = unix_now();
        }
    }

    fn remove(&mut self, id: &str) -> bool {
        let before = self.records.len();
        self.records.retain(|r| r.id != id);
        self.invitations.retain(|i| i.device.as_deref() != Some(id));
        self.connections.retain(|_, (device, _)| device != id);
        self.records.len() < before
    }

    fn list(&self) -> Vec<Device> {
        let device = |r: &Record| Device {
            id: r.id.clone(),
            name: r.name.clone(),
            paired_at: r.paired_at,
            last_seen: r.last_seen,
            connected: self.connections.values().any(|(device, _)| *device == r.id),
        };
        self.records.iter().map(device).collect()
    }
}

fn unix_now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map(|d| d.as_secs()).unwrap_or_default()
}

/// Replaces `path` in one go, with a file that only this user can read.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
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
    std::fs::rename(&tmp, path)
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
        let paired = devices.pair(&pair_proof(code), &NONCE, "iPhone", None, now);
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

    #[test]
    fn a_code_works_once() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, expires_at) = devices.invite(now).unwrap();
        assert_eq!(expires_at - now, INVITATION);
        let (admitted, secret) = pair(&devices, &code, now).unwrap();
        assert!(pair(&devices, &code, now).is_none());
        let proof = hello_proof(&admitted.device, &secret, &NONCE);
        assert!(devices.hello(&proof, &NONCE).is_some());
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
        let garbage = devices.pair("nonsense", &NONCE, "", None, now).unwrap();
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
        // Read on the network, and sent again to another nonce.
        assert!(devices.hello(&proof, &[8; 32]).is_none());
        // The hash, read from the file, in place of the secret.
        let stolen = hello_proof(&admitted.device, &hash(&secret), &NONCE);
        assert!(devices.hello(&stolen, &NONCE).is_none());
        let unknown = hello_proof("someone", &secret, &NONCE);
        assert!(devices.hello(&unknown, &NONCE).is_none());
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
        let proof = hello_proof(&admitted.device, &secret, &NONCE);
        assert!(again.hello(&proof, &NONCE).is_some());
        assert!(again.list()[0].connected);
        assert!(again.remove(&admitted.device));
        assert!(!again.remove(&admitted.device));
        assert!(Devices::load(path).list().is_empty());
    }

    #[test]
    fn a_damaged_file_means_no_phones() {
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
        let proof = hello_proof("a", &[0; 32], &NONCE);
        assert!(devices.hello(&proof, &NONCE).is_none());
    }

    #[test]
    fn a_removed_phone_is_cut_off_everywhere() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (mut admitted, secret) = pair(&devices, &code, now).unwrap();
        // Its home screen comes in with a secret of its own.
        let home = devices.invite_home(&admitted.device, now).unwrap();
        let (mut at_home, home_secret) = pair(&devices, &home, now).unwrap();
        assert_eq!(at_home.device, admitted.device);
        assert_eq!(devices.list().len(), 1);
        for secret in [&secret, &home_secret] {
            let proof = hello_proof(&admitted.device, secret, &NONCE);
            assert!(devices.hello(&proof, &NONCE).is_some());
        }

        let pending = devices.invite_home(&admitted.device, now).unwrap();
        assert!(admitted
            .removed
            .try_recv()
            .is_err_and(|e| e == oneshot::error::TryRecvError::Empty));
        assert!(devices.remove(&admitted.device));
        for connection in [&mut admitted, &mut at_home] {
            let closed = connection.removed.try_recv().unwrap_err();
            assert_eq!(closed, oneshot::error::TryRecvError::Closed);
        }
        for secret in [&secret, &home_secret] {
            let proof = hello_proof(&admitted.device, secret, &NONCE);
            assert!(devices.hello(&proof, &NONCE).is_none());
        }
        assert!(pair(&devices, &pending, now).is_none());
    }

    #[test]
    fn a_phone_paired_again_takes_its_own_place() {
        let (_dir, devices) = devices();
        let now = Instant::now();
        let (code, _) = devices.invite(now).unwrap();
        let (first, secret) = pair(&devices, &code, now).unwrap();
        let (code, _) = devices.invite(now).unwrap();
        let before = hello_proof(&first.device, &secret, &NONCE);
        let paired = devices.pair(&pair_proof(&code), &NONCE, "iPhone", Some(&before), now);
        let device = paired.unwrap().unwrap().admitted.device;
        assert_ne!(device, first.device);
        assert_eq!(devices.list().len(), 1);
        // Someone who only names it takes nothing.
        let (code, _) = devices.invite(now).unwrap();
        let liar = hello_proof(&device, &secret, &NONCE);
        let paired = devices.pair(&pair_proof(&code), &NONCE, "iPhone", Some(&liar), now);
        assert!(paired.unwrap().is_some());
        assert_eq!(devices.list().len(), 2);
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
