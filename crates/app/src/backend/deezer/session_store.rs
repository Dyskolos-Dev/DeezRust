//! The saved session: the ARL and the account it opens, protected on disk.
//!
//! On Windows the file is wrapped with DPAPI: only the same Windows user on the same machine can
//! read it. Elsewhere the keyring of the session seals it ([`Vault`]); without a keyring it holds
//! the plain session with owner-only permissions, until there is one.
//!
//! With a keyring, reading and writing may wait for the user to unlock it
//! ([`SessionStore::can_wait`]): not from the UI thread, nor from an async task.
use dz_core::User;
use dz_deezer::SessionState;
#[cfg(not(windows))]
use dz_offline::Vault;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSession {
    #[serde(flatten)]
    pub state: SessionState,
    /// The account as last seen, to start without network.
    #[serde(default, deserialize_with = "if_readable")]
    pub user: Option<User>,
}

/// An account saved by another version must not cost the user their session.
fn if_readable<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<User>, D::Error> {
    let user = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(user).unwrap_or_default())
}

/// The saved session is there, but the keyring that protects it is locked or absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfReach;

/// The right to write the file, until the next [`SessionStore::turn`] or
/// [`SessionStore::clear`]: a save that waited for the keyring must not undo a logout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn(u64);

/// Why the content of the file cannot be had.
enum Unreadable {
    /// It may be another time.
    #[cfg_attr(windows, allow(dead_code, reason = "DPAPI is always there"))]
    ForNow(String),
    Damaged(String),
}

pub struct SessionStore {
    path: PathBuf,
    #[cfg(not(windows))]
    vault: Vault,
    /// Held while the file changes.
    turn: Mutex<Turn>,
}

impl SessionStore {
    /// On Linux the session is only protected [`with_vault`](Self::with_vault).
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            #[cfg(not(windows))]
            vault: Vault::none(),
            turn: Mutex::new(Turn(0)),
        }
    }

    #[cfg(not(windows))]
    pub fn with_vault(self, vault: Vault) -> Self {
        Self { vault, ..self }
    }

    /// The file of the installed app.
    pub fn default_path() -> PathBuf {
        dz_core::paths::config_dir().join("deezer-session.bin")
    }

    /// Reading and writing may wait for a keyring.
    pub fn can_wait(&self) -> bool {
        #[cfg(windows)]
        return false;
        #[cfg(not(windows))]
        self.vault.can_wait()
    }

    /// The saved session; `None` when there is none or it cannot be read (another Windows
    /// user's file, a damaged one…): logging in again replaces it. Never asks for a password.
    pub fn load(&self) -> Option<SavedSession> {
        self.open(false).unwrap_or_default()
    }

    /// The same, where the user may be asked to unlock their keyring if `ask`; the session may
    /// then come another time.
    pub fn open(&self, ask: bool) -> Result<Option<SavedSession>, OutOfReach> {
        let turn = *self.changing();
        let file = match std::fs::read(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                tracing::warn!("cannot read the saved session: {e}");
                return Ok(None);
            }
        };
        let session = self.unprotect(&file, ask).and_then(|json| {
            serde_json::from_slice(&json).map_err(|e| Unreadable::Damaged(e.to_string()))
        });
        match session {
            Ok(session) => {
                self.protect_better(turn, &file);
                Ok(Some(session))
            }
            Err(Unreadable::ForNow(e)) => {
                tracing::warn!("the saved session is out of reach: {e}");
                Err(OutOfReach)
            }
            Err(Unreadable::Damaged(e)) => {
                tracing::warn!("the saved session is unusable: {e}");
                Ok(None)
            }
        }
    }

    #[cfg(test)]
    pub fn save(&self, session: &SavedSession) -> io::Result<()> {
        self.save_in(self.turn(), session, false)
    }

    /// Announces a save, which replaces any that did not end yet.
    pub fn turn(&self) -> Turn {
        let mut turn = self.changing();
        turn.0 += 1;
        *turn
    }

    /// Saves `session` unless the `turn` is over. `ask`: the user just logged in, and may be asked
    /// to unlock their keyring.
    pub fn save_in(&self, turn: Turn, session: &SavedSession, ask: bool) -> io::Result<()> {
        let json = serde_json::to_vec(session).map_err(io::Error::other)?;
        let file = self.protect(&json, ask)?;
        self.write(turn, &file)
    }

    fn write(&self, turn: Turn, file: &[u8]) -> io::Result<()> {
        let current = self.changing();
        if *current != turn {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tmp");
        write_private(&tmp, file)?;
        std::fs::rename(&tmp, &self.path)
    }

    /// Never waits for the keyring.
    pub fn clear(&self) -> io::Result<()> {
        let mut turn = self.changing();
        turn.0 += 1;
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn changing(&self) -> MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(windows)]
impl SessionStore {
    fn protect(&self, json: &[u8], _ask: bool) -> io::Result<Vec<u8>> {
        platform::protect(json)
    }

    fn unprotect(&self, file: &[u8], _ask: bool) -> Result<Vec<u8>, Unreadable> {
        platform::unprotect(file).map_err(|e| Unreadable::Damaged(e.to_string()))
    }

    /// DPAPI is always there.
    fn protect_better(&self, _turn: Turn, _file: &[u8]) {}
}

/// What the session is sealed for in the [`Vault`].
#[cfg(not(windows))]
const PURPOSE: &str = "session";

#[cfg(not(windows))]
impl SessionStore {
    fn protect(&self, json: &[u8], ask: bool) -> io::Result<Vec<u8>> {
        if ask {
            self.vault.ask_again();
        }
        Ok(self.vault.seal(PURPOSE, json, ask).unwrap_or_else(|e| {
            tracing::warn!("the session stays in a file only this account can read: {e}");
            json.to_vec()
        }))
    }

    fn unprotect(&self, file: &[u8], ask: bool) -> Result<Vec<u8>, Unreadable> {
        if !Vault::is_sealed(file) {
            return Ok(file.to_vec());
        }
        self.vault.open(PURPOSE, file, ask).map_err(|e| {
            if e.is_temporary() {
                Unreadable::ForNow(e.to_string())
            } else {
                Unreadable::Damaged(e.to_string())
            }
        })
    }

    /// A session saved while there was no keyring goes to the one there is now. It is not worth
    /// a prompt: there will be other starts.
    fn protect_better(&self, turn: Turn, file: &[u8]) {
        if Vault::is_sealed(file) || !self.vault.can_wait() {
            return;
        }
        let sealed = match self.vault.seal(PURPOSE, file, false) {
            Ok(sealed) => sealed,
            Err(e) => {
                tracing::warn!("the session stays in a file only this account can read: {e}");
                return;
            }
        };
        match self.write(turn, &sealed) {
            Ok(()) => tracing::info!("the session is now protected by the keyring"),
            Err(e) => tracing::warn!("the session stays in its plain file: {e}"),
        }
    }
}

/// Writes a file only this user can read, which is on the disk once this returns.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(windows)]
mod platform {
    use std::io;
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    /// Binds the file to this use: another DPAPI blob of the same user is rejected.
    const ENTROPY: &[u8] = b"DeezRust session v1";

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr().cast_mut(),
        }
    }

    const EMPTY: CRYPT_INTEGER_BLOB = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    /// The bytes DPAPI put in `out`, or the error of the call that returned `ok`.
    ///
    /// # Safety
    /// When `ok` is not 0, `out` must have been filled in by a DPAPI call.
    unsafe fn take(ok: i32, out: CRYPT_INTEGER_BLOB) -> io::Result<Vec<u8>> {
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(bytes)
    }

    pub fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = EMPTY;
        // SAFETY: the input blobs point at live slices during the call; `take` frees `out`.
        unsafe {
            let ok = CryptProtectData(
                &blob(data),
                ptr::null(),
                &blob(ENTROPY),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            );
            take(ok, out)
        }
    }

    pub fn unprotect(file: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = EMPTY;
        // SAFETY: as in `protect`.
        unsafe {
            let ok = CryptUnprotectData(
                &blob(file),
                ptr::null_mut(),
                &blob(ENTROPY),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            );
            take(ok, out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(arl: &str) -> SavedSession {
        SavedSession {
            state: SessionState::new(arl),
            user: None,
        }
    }

    #[test]
    fn sessions_saved_before_the_account_was_kept_still_load() {
        let json = r#"{"arl":"abc","language":"fr"}"#;
        let session: SavedSession = serde_json::from_str(json).unwrap();
        assert_eq!((session.state.arl.as_str(), session.user), ("abc", None));
    }

    #[test]
    fn a_session_is_saved_protected_and_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("session");
        let store = SessionStore::new(path.clone());
        assert_eq!(store.load(), None);
        store.clear().unwrap();

        let session = SavedSession {
            state: SessionState::new("0123456789abcdef"),
            user: Some(User {
                name: "Ada".into(),
                ..User::default()
            }),
        };
        store.save(&session).unwrap();
        assert_eq!(store.load(), Some(session.clone()));
        if cfg!(windows) {
            let raw = std::fs::read(&path).unwrap();
            assert!(!raw.windows(16).any(|w| w == session.state.arl.as_bytes()));
        }
        store.save(&saved("fedcba")).unwrap();
        assert_eq!(store.load().unwrap().state.arl, "fedcba");
        store.clear().unwrap();
        assert_eq!(store.load(), None);
    }

    #[test]
    fn a_save_that_comes_after_the_logout_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("session"));
        let slow = store.turn();
        store.clear().unwrap();
        store.save_in(slow, &saved("old"), true).unwrap();
        assert_eq!(store.load(), None);
        // Nor does it replace a newer one.
        let slow = store.turn();
        store.save(&saved("new")).unwrap();
        store.save_in(slow, &saved("old"), true).unwrap();
        assert_eq!(store.load(), Some(saved("new")));
    }

    #[cfg(unix)]
    #[test]
    fn a_session_without_a_keyring_is_for_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session");
        let store = SessionStore::new(path.clone());
        store.save(&saved("abc")).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Sealed by a keyring that is not there: it waits for it.
        let sealed = b"DZV1 and thirty more bytes at least, for the key and the nonce";
        std::fs::write(&path, sealed).unwrap();
        assert_eq!(store.open(true), Err(OutOfReach));
        assert_eq!(std::fs::read(&path).unwrap(), sealed);
    }

    #[test]
    fn a_damaged_file_counts_as_no_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session");
        std::fs::write(&path, b"junk").unwrap();
        assert_eq!(SessionStore::new(path).load(), None);
    }

    #[test]
    fn an_account_of_another_version_keeps_the_session() {
        let json = r#"{"arl":"abc","language":"fr","user":{"id":5,"name":"Ada"}}"#;
        let saved: SavedSession = serde_json::from_str(json).unwrap();
        assert_eq!((saved.state.arl.as_str(), saved.user), ("abc", None));
    }
}
