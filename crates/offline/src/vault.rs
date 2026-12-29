//! Protects small files with the keyring of the session, as DPAPI does on Windows.
//!
//! The keyring (GNOME Keyring, KWallet: anything that offers the Secret Service) holds one random
//! key for DeezRust. Files are sealed with it (AES-256-GCM) and name it, so that a file never
//! gets confused with the key of another keyring: whoever reads the disk without the keyring gets
//! nothing.
//!
//! A keyring can be locked, or not there at all. A [`Vault`] then refuses with a reason
//! ([`Refusal`]), and what to do is the caller's choice: [`Refusal::is_temporary`] tells what
//! could be read another time, which must not be thrown away.
//!
//! These calls wait for the keyring, sometimes for the user to type a password: never call them
//! from the UI thread.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::{Aead, OsRng, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};

use crate::secret_service::SecretService;

/// Starts every sealed file; the key's id, the nonce and the ciphertext follow.
const MAGIC: &[u8; 4] = b"DZV1";
const ID_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const HEADER_LEN: usize = MAGIC.len() + ID_LEN;

pub(crate) type KeyId = [u8; ID_LEN];
pub(crate) type Key = [u8; 32];

/// Why a [`Vault`] did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("there is no keyring")]
    Absent,
    #[error("the keyring is locked")]
    Locked,
    #[error("the keyring failed: {0}")]
    Failed(String),
    #[error("the keyring no longer has the key of this file")]
    KeyGone,
    #[error("the file is damaged")]
    Damaged,
}

impl Refusal {
    /// The same file may open later, once the keyring is back or unlocked.
    pub fn is_temporary(&self) -> bool {
        matches!(self, Self::Absent | Self::Locked | Self::Failed(_))
    }
}

/// Where the keys are kept. `ask`: the user may be shown a password prompt.
pub(crate) trait Keyring: Send + Sync {
    /// The key `id`, `None` when an open keyring does not have it.
    fn get(&self, id: &KeyId, ask: bool) -> Result<Option<Key>, Refusal>;
    /// Any key of DeezRust.
    fn any(&self, ask: bool) -> Result<Option<(KeyId, Key)>, Refusal>;
    fn add(&self, id: &KeyId, key: &Key, ask: bool) -> Result<(), Refusal>;
}

/// Cheap to clone: all clones share the same keys.
#[derive(Clone)]
pub struct Vault(Option<Arc<Inner>>);

struct Inner {
    keyring: Box<dyn Keyring>,
    /// Held during a prompt, so that there is only one at a time.
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    keys: HashMap<KeyId, Key>,
    /// The one new files are sealed with.
    current: Option<KeyId>,
    /// The user closed a prompt: do not insist.
    declined: bool,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Vault(keyring)"
        } else {
            "Vault(none)"
        })
    }
}

impl Vault {
    /// The keyring of the user's session.
    pub fn system() -> Self {
        Self::with(SecretService)
    }

    /// No keyring: nothing can be sealed.
    pub fn none() -> Self {
        Self(None)
    }

    pub(crate) fn with(keyring: impl Keyring + 'static) -> Self {
        Self(Some(Arc::new(Inner {
            keyring: Box::new(keyring),
            known: Mutex::default(),
        })))
    }

    /// Calls may take long: there is a keyring to wait for.
    pub fn can_wait(&self) -> bool {
        self.0.is_some()
    }

    /// The user just asked for something that needs the keyring: prompts are welcome again, even
    /// if they closed one before.
    pub fn ask_again(&self) {
        // While a prompt is open there is nothing to ask again.
        if let Some(mut known) = self.0.as_ref().and_then(|i| i.known.try_lock().ok()) {
            known.declined = false;
        }
    }

    /// Whether `file` was made by [`Vault::seal`].
    pub fn is_sealed(file: &[u8]) -> bool {
        file.starts_with(MAGIC)
    }

    /// `data` as only this keyring can open it, for the same `purpose`. `ask`: a prompt may be
    /// shown to unlock the keyring.
    pub fn seal(&self, purpose: &str, data: &[u8], ask: bool) -> Result<Vec<u8>, Refusal> {
        let inner = self.0.as_deref().ok_or(Refusal::Absent)?;
        let (id, key) = inner.current(ask)?;
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&id);
        let mut nonce = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce);
        let sealed = cipher(&key)
            .encrypt(
                &nonce.into(),
                Payload {
                    msg: data,
                    aad: &bound_to(&file, purpose),
                },
            )
            .map_err(|_| Refusal::Failed("cannot encrypt".into()))?;
        file.extend_from_slice(&nonce);
        file.extend(sealed);
        Ok(file)
    }

    /// The content of a sealed `file`.
    pub fn open(&self, purpose: &str, file: &[u8], ask: bool) -> Result<Vec<u8>, Refusal> {
        if !Self::is_sealed(file) || file.len() < HEADER_LEN + NONCE_LEN {
            return Err(Refusal::Damaged);
        }
        let inner = self.0.as_deref().ok_or(Refusal::Absent)?;
        let (header, rest) = file.split_at(HEADER_LEN);
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        let id: KeyId = header[MAGIC.len()..]
            .try_into()
            .map_err(|_| Refusal::Damaged)?;
        let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(|_| Refusal::Damaged)?;
        let key = inner.key(&id, ask)?;
        cipher(&key)
            .decrypt(
                &nonce.into(),
                Payload {
                    msg: sealed,
                    aad: &bound_to(header, purpose),
                },
            )
            .map_err(|_| Refusal::Damaged)
    }
}

fn cipher(key: &Key) -> Aes256Gcm {
    Aes256Gcm::new(key.into())
}

/// A file sealed for one purpose does not open for another.
fn bound_to(header: &[u8], purpose: &str) -> Vec<u8> {
    [header, purpose.as_bytes()].concat()
}

impl Inner {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn key(&self, id: &KeyId, ask: bool) -> Result<Key, Refusal> {
        let mut known = self.known();
        if let Some(key) = known.keys.get(id) {
            return Ok(*key);
        }
        let found = known.asking(ask, |ask| self.keyring.get(id, ask))?;
        let key = found.ok_or(Refusal::KeyGone)?;
        known.keys.insert(*id, key);
        known.current.get_or_insert(*id);
        Ok(key)
    }

    /// The key to seal with, made and put in the keyring the first time.
    fn current(&self, ask: bool) -> Result<(KeyId, Key), Refusal> {
        let mut known = self.known();
        if let Some((id, key)) = known
            .current
            .and_then(|id| Some((id, *known.keys.get(&id)?)))
        {
            return Ok((id, key));
        }
        let (id, key) = known.asking(ask, |ask| {
            if let Some(found) = self.keyring.any(ask)? {
                return Ok(found);
            }
            let (mut id, mut key) = (KeyId::default(), Key::default());
            OsRng.fill_bytes(&mut id);
            OsRng.fill_bytes(&mut key);
            self.keyring.add(&id, &key, ask)?;
            // What it does not give back must not lock anything away.
            match self.keyring.get(&id, false)? {
                Some(kept) if kept == key => Ok((id, key)),
                _ => Err(Refusal::Failed("it did not keep the key".into())),
            }
        })?;
        known.keys.insert(id, key);
        known.current = Some(id);
        Ok((id, key))
    }
}

impl Known {
    /// Runs `f`, which may only prompt if the user did not close the last prompt.
    fn asking<T>(
        &mut self,
        ask: bool,
        f: impl FnOnce(bool) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        let ask = ask && !self.declined;
        let result = f(ask);
        if ask && matches!(result, Err(Refusal::Locked)) {
            self.declined = true;
        }
        result
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A keyring in memory, in the states a real one can be in.
    #[derive(Clone, Default)]
    pub struct Memory(Arc<MemoryState>);

    #[derive(Default)]
    pub struct MemoryState {
        keys: Mutex<HashMap<KeyId, Key>>,
        /// What every call answers, if set.
        refusal: Mutex<Option<Refusal>>,
        prompts: AtomicUsize,
    }

    impl Memory {
        pub fn refuse(&self, refusal: Option<Refusal>) {
            *self.0.refusal.lock().unwrap() = refusal;
        }

        pub fn forget(&self) {
            self.0.keys.lock().unwrap().clear();
        }

        pub fn prompts(&self) -> usize {
            self.0.prompts.load(Ordering::Relaxed)
        }

        fn check(&self, ask: bool) -> Result<(), Refusal> {
            let refusal = self.0.refusal.lock().unwrap().clone();
            if ask && refusal == Some(Refusal::Locked) {
                self.0.prompts.fetch_add(1, Ordering::Relaxed);
            }
            refusal.map_or(Ok(()), Err)
        }
    }

    impl Keyring for Memory {
        fn get(&self, id: &KeyId, ask: bool) -> Result<Option<Key>, Refusal> {
            self.check(ask)?;
            Ok(self.0.keys.lock().unwrap().get(id).copied())
        }

        fn any(&self, ask: bool) -> Result<Option<(KeyId, Key)>, Refusal> {
            self.check(ask)?;
            let keys = self.0.keys.lock().unwrap();
            Ok(keys.iter().next().map(|(id, key)| (*id, *key)))
        }

        fn add(&self, id: &KeyId, key: &Key, ask: bool) -> Result<(), Refusal> {
            self.check(ask)?;
            self.0.keys.lock().unwrap().insert(*id, *key);
            Ok(())
        }
    }

    #[test]
    fn what_is_sealed_opens_again_even_after_a_restart() {
        let keyring = Memory::default();
        let file = Vault::with(keyring.clone())
            .seal("test", b"a secret", true)
            .unwrap();
        assert!(Vault::is_sealed(&file));
        assert!(!file.windows(8).any(|w| w == b"a secret"));
        let later = Vault::with(keyring.clone());
        assert_eq!(later.open("test", &file, true).unwrap(), b"a secret");
        // One key serves for everything.
        later.seal("other", b"more", true).unwrap();
        assert_eq!(keyring.0.keys.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_file_only_opens_whole_and_for_its_purpose() {
        let vault = Vault::with(Memory::default());
        let mut file = vault.seal("test", b"a secret", true).unwrap();
        assert_eq!(vault.open("other", &file, true), Err(Refusal::Damaged));
        assert_eq!(vault.open("test", b"DZV1", true), Err(Refusal::Damaged));
        *file.last_mut().unwrap() ^= 1;
        assert_eq!(vault.open("test", &file, true), Err(Refusal::Damaged));
    }

    #[test]
    fn a_closed_prompt_does_not_come_back_by_itself() {
        let keyring = Memory::default();
        let file = Vault::with(keyring.clone()).seal("t", b"x", true).unwrap();
        keyring.refuse(Some(Refusal::Locked));
        let vault = Vault::with(keyring.clone());
        assert_eq!(vault.open("t", &file, false), Err(Refusal::Locked));
        assert_eq!(keyring.prompts(), 0);
        assert_eq!(vault.open("t", &file, true), Err(Refusal::Locked));
        assert_eq!(vault.open("t", &file, true), Err(Refusal::Locked));
        assert_eq!(keyring.prompts(), 1);
        vault.ask_again();
        assert_eq!(vault.open("t", &file, true), Err(Refusal::Locked));
        assert_eq!(keyring.prompts(), 2);
        keyring.refuse(None);
        assert_eq!(vault.open("t", &file, false).unwrap(), b"x");
    }

    #[test]
    fn a_key_that_is_gone_is_told_from_one_out_of_reach() {
        let keyring = Memory::default();
        let file = Vault::with(keyring.clone()).seal("t", b"x", true).unwrap();
        let reopened = || Vault::with(keyring.clone()).open("t", &file, true);
        keyring.refuse(Some(Refusal::Absent));
        assert!(reopened().unwrap_err().is_temporary());
        keyring.refuse(None);
        keyring.forget();
        assert_eq!(reopened(), Err(Refusal::KeyGone));
        assert!(!Refusal::KeyGone.is_temporary());
        assert_eq!(Vault::none().open("t", &file, true), Err(Refusal::Absent));
    }
}
