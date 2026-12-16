//! One DeezRust at a time: starting it again shows the window of the one that runs.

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
    pub struct Instance;

    impl Instance {
        pub fn acquire(_name: &str) -> Option<Self> {
            Some(Self)
        }

        pub fn on_launch(self, _show: impl Fn() + Send + 'static) {}
    }
}
