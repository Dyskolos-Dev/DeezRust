//! The saved session: the ARL, protected on disk.
//!
//! On Windows the file is wrapped with DPAPI: only the same Windows user on the same machine can
//! read it. Elsewhere it holds the plain session with owner-only permissions.
use dz_deezer::SessionState;
use std::io;
use std::path::{Path, PathBuf};

pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// The store of the installed app.
    pub fn default_location() -> Self {
        Self::new(dz_core::paths::config_dir().join("deezer-session.bin"))
    }

    /// The saved session; `None` when there is none or it cannot be read (another Windows
    /// user's file, a damaged one…): logging in again replaces it.
    pub fn load(&self) -> Option<SessionState> {
        let file = match std::fs::read(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(e) => {
                tracing::warn!("cannot read the saved session: {e}");
                return None;
            }
        };
        let state = platform::unprotect(&file)
            .and_then(|json| serde_json::from_slice(&json).map_err(io::Error::other));
        match state {
            Ok(state) => Some(state),
            Err(e) => {
                tracing::warn!("the saved session is unusable: {e}");
                None
            }
        }
    }

    pub fn save(&self, state: &SessionState) -> io::Result<()> {
        let json = serde_json::to_vec(state).map_err(io::Error::other)?;
        let file = platform::protect(&json)?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tmp");
        write_private(&tmp, &file)?;
        std::fs::rename(&tmp, &self.path)
    }

    pub fn clear(&self) -> io::Result<()> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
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

#[cfg(not(windows))]
mod platform {
    use std::io;

    pub fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
        Ok(data.to_vec())
    }

    pub fn unprotect(file: &[u8]) -> io::Result<Vec<u8>> {
        Ok(file.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_saved_protected_and_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("session");
        let store = SessionStore::new(path.clone());
        assert_eq!(store.load(), None);
        store.clear().unwrap();

        let state = SessionState::new("0123456789abcdef");
        store.save(&state).unwrap();
        assert_eq!(store.load(), Some(state.clone()));
        if cfg!(windows) {
            let raw = std::fs::read(&path).unwrap();
            assert!(!raw.windows(16).any(|w| w == state.arl.as_bytes()));
        }
        store.save(&SessionState::new("fedcba")).unwrap();
        assert_eq!(store.load().unwrap().arl, "fedcba");
        store.clear().unwrap();
        assert_eq!(store.load(), None);
    }

    #[test]
    fn a_damaged_file_counts_as_no_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session");
        std::fs::write(&path, b"junk").unwrap();
        assert_eq!(SessionStore::new(path).load(), None);
    }
}
