//! The app's side of the login window (see [`crate::login_window`]).
use super::Shared;
use crate::backend::{BackendError, BackendResult};
use crate::login_window::ARL_PREFIX;
#[cfg(windows)]
use crate::login_window::{data_dir, FLAG};
use dz_deezer::{Error, Session};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

/// Opens the window and waits for an ARL that Deezer accepts; `None` when the window is closed
/// before. Dropping the future closes the window.
pub async fn ask(shared: &Arc<Shared>) -> BackendResult<Option<Session>> {
    let i18n = shared.i18n();
    let failed =
        |detail: String| BackendError::new(i18n.tf("login.window_failed", &[("error", &detail)]));
    remove_data();
    let exe = std::env::current_exe().map_err(|e| failed(e.to_string()))?;
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new(exe);
        command.arg(FLAG).stderr(Stdio::null());
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let window = exe.with_file_name(HELPER);
        if !window.is_file() {
            return Err(BackendError::new(i18n.t("login.window_missing")));
        }
        let mut command = Command::new(window);
        // These were for our own window.
        command
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env_remove("DESKTOP_STARTUP_ID");
        command
    };
    let mut window = command
        .arg(i18n.t("login.window_title"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| failed(e.to_string()))?;
    // The window closes when this end does.
    let open = window.stdin.take();
    let stdout = window
        .stdout
        .take()
        .ok_or_else(|| failed("no output".to_owned()))?;
    let mut lines = BufReader::new(stdout).lines();
    let mut session = Ok(None);
    while let Ok(Some(line)) = lines.next_line().await {
        let Some(arl) = line.strip_prefix(ARL_PREFIX) else {
            continue;
        };
        match shared.sign_in(arl.to_owned()).await {
            Ok(s) => {
                session = Ok(Some(s));
                break;
            }
            // A visitor's cookie, from before the login: wait for the next one.
            Err(Error::InvalidArl) => {}
            Err(e) => {
                session = Err(shared.phrase(&e));
                break;
            }
        }
    }
    drop(open);
    let closed = tokio::time::timeout(Duration::from_secs(5), window.wait()).await;
    if let (Ok(None), Ok(Ok(status))) = (&session, &closed) {
        #[cfg(not(windows))]
        if status.code() == Some(NOT_LOADED) {
            return Err(BackendError::new(i18n.t("login.window_webkit")));
        }
        if !status.success() {
            session = Err(failed(status.to_string()));
        }
    }
    if closed.is_err() {
        let _ = window.kill().await;
    }
    remove_data();
    session
}

/// The login window's executable, beside DeezRust's own (crates/login).
#[cfg(not(windows))]
const HELPER: &str = "deezrust-login";
/// The exit code of a program whose libraries are not all there: here, WebKitGTK.
#[cfg(not(windows))]
const NOT_LOADED: i32 = 127;

/// On Linux, the window writes nothing.
#[cfg(not(windows))]
fn remove_data() {}

/// The WebView may still hold some files for a moment: what stays goes next time.
#[cfg(windows)]
fn remove_data() {
    let _ = std::fs::remove_dir_all(data_dir());
}
