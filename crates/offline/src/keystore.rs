//! The per-install encryption key of the offline library.
//!
//! Generated once, then kept in a small file outside the library folder (so moving the library
//! does not lose it). On Windows the key is wrapped with DPAPI: only the same Windows user on the
//! same machine can unwrap it. Elsewhere the file holds the raw key with owner-only permissions.
use std::fs;
use std::path::Path;

use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::OsRng;

use crate::error::{Error, Result};

pub(crate) const KEY_LEN: usize = 32;

pub(crate) struct LoadedKey {
    pub key: [u8; KEY_LEN],
    /// True when no usable key existed and a new one was generated: files sealed with an earlier
    /// key can no longer be read.
    pub created: bool,
}

pub(crate) fn load_or_create(path: &Path) -> Result<LoadedKey> {
    match fs::read(path) {
        Ok(bytes) => match platform::unprotect(&bytes) {
            Ok(key) => {
                return Ok(LoadedKey {
                    key,
                    created: false,
                })
            }
            Err(e) => tracing::warn!(
                "offline key at {} is unusable ({e}); generating a new one",
                path.display()
            ),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mut key = [0u8; KEY_LEN];
    OsRng.fill_bytes(&mut key);
    let blob = platform::protect(&key)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    platform::write_private(&tmp, &blob)?;
    fs::rename(&tmp, path)?;
    Ok(LoadedKey { key, created: true })
}

fn to_key(bytes: &[u8]) -> Result<[u8; KEY_LEN]> {
    bytes
        .try_into()
        .map_err(|_| Error::Key(format!("key has {} bytes, expected {KEY_LEN}", bytes.len())))
}

#[cfg(windows)]
mod platform {
    use std::path::Path;
    use std::ptr;

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    use super::{to_key, Error, KEY_LEN};

    const MAGIC: &[u8; 4] = b"DZK1";
    /// Binds the blob to this use: another DPAPI blob of the same user is rejected.
    const ENTROPY: &[u8] = b"DeezRust offline library key v1";

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        }
    }

    /// Copies the bytes of a DPAPI-allocated blob and frees it.
    ///
    /// # Safety
    /// `out` must have been filled in by a successful DPAPI call.
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        bytes
    }

    pub fn protect(key: &[u8; KEY_LEN]) -> Result<Vec<u8>, Error> {
        let input = blob(key);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        // SAFETY: the blobs point at live slices for the duration of the call; `out` is freed by `take`.
        let ok = unsafe {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(Error::Key(format!(
                "DPAPI protect failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let mut file = MAGIC.to_vec();
        // SAFETY: the call above succeeded.
        file.extend(unsafe { take(out) });
        Ok(file)
    }

    pub fn unprotect(file: &[u8]) -> Result<[u8; KEY_LEN], Error> {
        let payload = file
            .strip_prefix(MAGIC.as_slice())
            .ok_or_else(|| Error::Key("not a DPAPI key file".into()))?;
        let input = blob(payload);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        // SAFETY: as in `protect`.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(Error::Key(format!(
                "DPAPI unprotect failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        // SAFETY: the call above succeeded.
        to_key(&unsafe { take(out) })
    }

    pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        // The file lives in the user's profile; DPAPI is what protects its content.
        std::fs::write(path, bytes)
    }
}

#[cfg(not(windows))]
mod platform {
    use std::io::Write;
    use std::path::Path;

    use super::{to_key, Error, KEY_LEN};

    const MAGIC: &[u8; 4] = b"DZK0";

    pub fn protect(key: &[u8; KEY_LEN]) -> Result<Vec<u8>, Error> {
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(key);
        Ok(file)
    }

    pub fn unprotect(file: &[u8]) -> Result<[u8; KEY_LEN], Error> {
        let payload = file
            .strip_prefix(MAGIC.as_slice())
            .ok_or_else(|| Error::Key("not a raw key file".into()))?;
        to_key(payload)
    }

    pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)?.write_all(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_created_once_and_reloaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("offline.key");
        let first = load_or_create(&path).unwrap();
        assert!(first.created);
        let again = load_or_create(&path).unwrap();
        assert!(!again.created);
        assert_eq!(first.key, again.key);
        let raw = std::fs::read(&path).unwrap();
        if cfg!(windows) {
            assert!(
                !raw.windows(KEY_LEN).any(|w| w == first.key),
                "DPAPI must wrap the key"
            );
        }
    }

    #[test]
    fn garbage_key_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("offline.key");
        std::fs::write(&path, b"junk").unwrap();
        let k = load_or_create(&path).unwrap();
        assert!(k.created);
        assert!(!load_or_create(&path).unwrap().created);
    }
}
