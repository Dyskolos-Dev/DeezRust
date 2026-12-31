//! Goes on where the last run stopped: what the app does with what comes back, and closing
//! properly when it is the system that closes it.
use super::*;
use dz_desktop::EventSender;

impl App {
    /// What was playing last time is about to be announced by the player, in pause.
    pub(super) fn on_resumed(&mut self, mix: Option<String>, heard_ms: u64) {
        self.fed_by(mix.as_deref());
        if let Some(id) = mix {
            self.playing_from(crate::stats::collection_name(&Collection::Mix(id)));
        }
        self.stats.resumed = Some(heard_ms);
    }

    /// The mix that fills the queue, if one does.
    pub(super) fn fed_by(&mut self, mix: Option<&str>) {
        self.flow_queue = mix.is_some_and(crate::ui::widgets::cover::is_flow_id);
    }
}

/// Quits as from the tray when the system asks (SIGTERM as a Linux session ends or a service
/// manager stops the app, Ctrl+C in a terminal). Asked twice, ends at once.
#[cfg(unix)]
pub(super) fn when_the_system_ends(_backend: BackendHandle, events: EventSender) {
    use tokio::signal::unix::{signal, SignalKind};
    let wait = async move {
        let mut term = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        for asked in 0.. {
            tokio::select! {
                _ = term.recv() => {}
                _ = interrupt.recv() => {}
            }
            if asked > 0 || events.send(DesktopEvent::Quit).is_err() {
                std::process::exit(1);
            }
        }
        Ok(())
    };
    let run = move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()?;
        runtime.block_on(wait)
    };
    let thread = std::thread::Builder::new().name("deezrust-signals".into());
    let started = thread.spawn(move || {
        let ended: std::io::Result<()> = run();
        if let Err(e) = ended {
            tracing::warn!("signals do not close the app properly: {e}");
        }
    });
    if let Err(e) = started {
        tracing::warn!("signals do not close the app properly: {e}");
    }
}

/// Saves what plays when the Windows session ends: Windows ends the app right after telling its
/// windows, without closing them.
#[cfg(windows)]
pub(super) fn when_the_system_ends(backend: BackendHandle, _events: EventSender) {
    session_end::watch(move || backend.save_playback());
}

/// A window of our own, never shown, to be told: those of iced ignore the message, and Windows
/// only sends it to top-level windows.
#[cfg(windows)]
mod session_end {
    use std::ptr;
    use windows_sys::w;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetWindowLongPtrW,
        RegisterClassW, SetWindowLongPtrW, GWLP_USERDATA, MSG, WM_ENDSESSION, WNDCLASSW,
        WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };

    type Hook = Box<dyn Fn() + Send>;

    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // Not when the end was called off.
        if message == WM_ENDSESSION && wparam != 0 {
            let hook = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Hook;
            // SAFETY: null, or the hook that `create` left there for good.
            if let Some(hook) = hook.as_ref() {
                hook();
            }
            return 0;
        }
        DefWindowProcW(window, message, wparam, lparam)
    }

    /// The window, whose messages come to this thread; null when Windows refuses it.
    fn create(hook: Hook) -> HWND {
        let class = w!("DeezRustSessionEnd");
        // SAFETY: the class and the strings outlive the calls; the hook is never freed, so that
        // the window can always reach it.
        unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                lpszClassName: class,
                ..Default::default()
            });
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if !window.is_null() {
                let hook = Box::into_raw(Box::new(hook));
                SetWindowLongPtrW(window, GWLP_USERDATA, hook as isize);
            }
            window
        }
    }

    /// Calls `hook` when the session ends, which Windows waits for (a few seconds).
    pub fn watch(hook: impl Fn() + Send + 'static) {
        let run = move || {
            if create(Box::new(hook)).is_null() {
                let e = std::io::Error::last_os_error();
                tracing::warn!("the end of the session is not seen: {e}");
                return;
            }
            let mut message = MSG::default();
            // SAFETY: `message` outlives the calls.
            unsafe {
                while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&message);
                }
            }
        };
        let thread = std::thread::Builder::new().name("deezrust-session-end".into());
        if let Err(e) = thread.spawn(run) {
            tracing::warn!("the end of the session is not seen: {e}");
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DestroyWindow, SendMessageW, WM_QUERYENDSESSION,
        };

        /// Only our own window is told here.
        #[test]
        fn the_hook_runs_when_the_session_really_ends() {
            let calls = Arc::new(AtomicU32::new(0));
            let counted = calls.clone();
            let window = create(Box::new(move || {
                counted.fetch_add(1, Ordering::Relaxed);
            }));
            assert!(!window.is_null());
            // SAFETY: a window of this thread.
            unsafe {
                assert_eq!(SendMessageW(window, WM_QUERYENDSESSION, 0, 0), 1, "agrees");
                SendMessageW(window, WM_ENDSESSION, 0, 0);
                assert_eq!(calls.load(Ordering::Relaxed), 0, "called off");
                SendMessageW(window, WM_ENDSESSION, 1, 0);
                assert_eq!(calls.load(Ordering::Relaxed), 1);
                DestroyWindow(window);
            }
        }
    }
}
