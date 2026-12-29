//! One DeezRust at a time: starting it again shows the window of the one that runs.

#[cfg(not(windows))]
pub use imp::take_token;
pub use imp::Instance;

#[cfg(windows)]
mod imp {
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

    /// Held by the DeezRust that runs. Windows takes its handles back when the process ends.
    pub struct Instance {
        /// Set by the ones started after it.
        shown: HANDLE,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    impl Instance {
        /// `None` when another one runs under this name: it has been told to show itself.
        pub fn acquire(name: &str) -> Option<Self> {
            let event = wide(&format!("Local\\{name}.Show"));
            let mutex = wide(&format!("Local\\{name}"));
            // SAFETY: the names are null-terminated and outlive the calls; the handles are never
            // closed, so they stay valid for the whole process.
            unsafe {
                // It remembers being set until the first instance waits on it.
                let shown = CreateEventW(ptr::null(), 0, 0, event.as_ptr());
                let held = CreateMutexW(ptr::null(), 0, mutex.as_ptr());
                let other = !held.is_null() && GetLastError() == ERROR_ALREADY_EXISTS;
                if other && !shown.is_null() {
                    // Windows only lets the process in front give the focus away.
                    AllowSetForegroundWindow(ASFW_ANY);
                    SetEvent(shown);
                    return None;
                }
                Some(Self { shown })
            }
        }

        /// Calls `show` each time DeezRust is started again.
        pub fn on_launch(self, show: impl Fn() + Send + 'static) {
            if self.shown.is_null() {
                return;
            }
            let shown = self.shown as usize;
            let waiting = std::thread::Builder::new().name("deezrust-instance".into());
            let spawned = waiting.spawn(move || {
                // SAFETY: see `acquire`: the handle is valid for the whole process.
                while unsafe { WaitForSingleObject(shown as HANDLE, INFINITE) } == WAIT_OBJECT_0 {
                    show();
                }
            });
            if let Err(e) = spawned {
                tracing::warn!("a second start will not show the window: {e}");
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::mpsc;
        use std::time::Duration;

        #[test]
        fn a_second_start_shows_the_first() {
            let name = format!("DeezRust-test-{}", std::process::id());
            let first = Instance::acquire(&name).expect("the first one runs");
            // Even when the first one does not listen yet.
            assert!(Instance::acquire(&name).is_none());
            let (tx, rx) = mpsc::channel();
            first.on_launch(move || tx.send(()).unwrap());
            let wait = Duration::from_secs(5);
            rx.recv_timeout(wait).expect("told of the second");
            assert!(Instance::acquire(&name).is_none());
            rx.recv_timeout(wait).expect("told of the third");
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
    use std::io::{self, Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::Duration;

    /// How long to look for a DeezRust that is starting or ending, and how often.
    const TRIES: u32 = 30;
    const RETRY: Duration = Duration::from_millis(100);
    /// What the one that runs reads at most, and waits for.
    const MAX_TOKEN: u64 = 4096;
    const READ: Duration = Duration::from_secs(1);

    /// See [`take_token`].
    static TOKEN: Mutex<Option<String>> = Mutex::new(None);

    /// What the last start left for the window to come to the front with, once: on Wayland, only
    /// what the user just clicked on (the launcher) can give the focus away.
    pub fn take_token() -> Option<String> {
        TOKEN.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Held by the DeezRust that runs. The system takes the lock back when the process ends,
    /// however it ends; the socket that a crash leaves behind means nothing without it.
    pub struct Instance {
        lock: Option<File>,
        /// Where the ones started after it knock.
        door: Option<UnixListener>,
    }

    impl Instance {
        /// `None` when another one runs under this name: it has been told to show itself.
        pub fn acquire(name: &str) -> Option<Self> {
            let Some(folder) = folder() else {
                tracing::warn!("no folder to tell whether DeezRust already runs");
                return Some(Self::alone());
            };
            let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
            Self::acquire_in(&folder, name, &token)
        }

        /// It cannot be known whether another one runs.
        fn alone() -> Self {
            Self {
                lock: None,
                door: None,
            }
        }

        fn acquire_in(folder: &Path, name: &str, token: &str) -> Option<Self> {
            let door = folder.join(format!("{name}.sock"));
            let lock = match OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .mode(0o600)
                .open(folder.join(format!("{name}.lock")))
            {
                Ok(lock) => lock,
                Err(e) => {
                    tracing::warn!("cannot tell whether DeezRust already runs: {e}");
                    return Some(Self::alone());
                }
            };
            for _ in 0..TRIES {
                match lock.try_lock() {
                    Ok(()) => return Some(Self::first(lock, &door)),
                    Err(TryLockError::WouldBlock) => {}
                    Err(TryLockError::Error(e)) => {
                        tracing::warn!("cannot tell whether DeezRust already runs: {e}");
                        return Some(Self::alone());
                    }
                }
                let knock = UnixStream::connect(&door).and_then(|mut s| {
                    s.set_write_timeout(Some(READ))?;
                    s.write_all(token.as_bytes())
                });
                match knock {
                    Ok(()) => return None,
                    // It is starting, or ending.
                    Err(_) => std::thread::sleep(RETRY),
                }
            }
            tracing::warn!("DeezRust already runs, but does not answer");
            None
        }

        fn first(lock: File, door: &Path) -> Self {
            let opened = match std::fs::remove_file(door) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => UnixListener::bind(door),
            };
            Self {
                lock: Some(lock),
                door: opened
                    .map_err(|e| tracing::warn!("a second start will not show the window: {e}"))
                    .ok(),
            }
        }

        /// Calls `show` each time DeezRust is started again.
        pub fn on_launch(self, show: impl Fn() + Send + 'static) {
            let waiting = std::thread::Builder::new().name("deezrust-instance".into());
            let spawned = waiting.spawn(move || {
                // As long as the process.
                let _lock = self.lock;
                for visitor in self.door.iter().flat_map(UnixListener::incoming) {
                    let token = visitor.and_then(|visitor| {
                        visitor.set_read_timeout(Some(READ))?;
                        let mut token = String::new();
                        visitor.take(MAX_TOKEN).read_to_string(&mut token)?;
                        Ok(token)
                    });
                    match token {
                        Ok(token) => {
                            *TOKEN.lock().unwrap_or_else(|e| e.into_inner()) =
                                (!token.is_empty()).then_some(token);
                            show();
                        }
                        Err(e) => {
                            tracing::warn!("a second start was not understood: {e}");
                            std::thread::sleep(RETRY);
                        }
                    }
                }
                // Without a door, only the lock matters.
                loop {
                    std::thread::park();
                }
            });
            if let Err(e) = spawned {
                tracing::warn!("a second start will not show the window: {e}");
            }
        }
    }

    /// A folder that only this user can write to: in the session's, or in their cache.
    fn folder() -> Option<PathBuf> {
        let session = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let session = session.filter(|dir| dir.is_absolute() && dir.is_dir());
        [
            session.map(|dir| dir.join("deezrust")),
            Some(dz_core::paths::cache_dir().join("run")),
        ]
        .into_iter()
        .flatten()
        .find(|folder| match private(folder) {
            Ok(private) => private,
            Err(e) => {
                tracing::debug!("{} cannot be used: {e}", folder.display());
                false
            }
        })
    }

    /// Makes `folder` if needed; whether it is a folder of ours that nobody else can write to
    /// (someone else may have made it first, in a shared place).
    fn private(folder: &Path) -> io::Result<bool> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        let found = std::fs::symlink_metadata(folder)?;
        let us = std::fs::metadata("/proc/self")?.uid();
        Ok(found.is_dir() && found.uid() == us && found.mode() & 0o022 == 0)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;
        use std::sync::mpsc;

        #[test]
        fn a_second_start_shows_the_first() {
            let dir = tempfile::tempdir().unwrap();
            let start = |token| Instance::acquire_in(dir.path(), "DeezRust", token);
            let first = start("").expect("the first one runs");
            // Even when the first one does not listen yet.
            assert!(start("").is_none());
            let (tx, rx) = mpsc::channel();
            first.on_launch(move || tx.send(take_token()).unwrap());
            let wait = Duration::from_secs(5);
            assert_eq!(rx.recv_timeout(wait).expect("told of the second"), None);
            assert!(start("from the launcher").is_none());
            let token = rx.recv_timeout(wait).expect("told of the third");
            assert_eq!(token.as_deref(), Some("from the launcher"));
            // The mock runs beside it.
            assert!(Instance::acquire_in(dir.path(), "DeezRust-mock", "").is_some());
        }

        #[test]
        fn what_a_crash_leaves_does_not_block_a_start() {
            let dir = tempfile::tempdir().unwrap();
            let door = dir.path().join("DeezRust.sock");
            std::fs::write(dir.path().join("DeezRust.lock"), "").unwrap();
            drop(UnixListener::bind(&door).unwrap());
            assert!(door.exists());
            let first = Instance::acquire_in(dir.path(), "DeezRust", "").expect("it starts");
            assert!(Instance::acquire_in(dir.path(), "DeezRust", "").is_none());
            drop(first);
            assert!(Instance::acquire_in(dir.path(), "DeezRust", "").is_some());
        }

        #[test]
        fn a_folder_others_can_write_to_is_not_trusted() {
            let dir = tempfile::tempdir().unwrap();
            let ours = dir.path().join("ours");
            assert!(private(&ours).unwrap());
            assert!(private(&ours).unwrap());
            std::fs::set_permissions(&ours, PermissionsExt::from_mode(0o777)).unwrap();
            assert!(!private(&ours).unwrap());
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(dir.path(), &link).unwrap();
            assert!(!private(&link).unwrap());
        }
    }
}
