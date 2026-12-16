//! The app's side of the login window (see [`crate::login_window`]).
use super::Shared;
use crate::backend::{BackendError, BackendResult};
use crate::login_window::{data_dir, ARL_PREFIX, FLAG};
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
    if !cfg!(windows) {
        return Err(BackendError::new(i18n.t("login.window_unsupported")));
    }
    let failed =
        |detail: String| BackendError::new(i18n.tf("login.window_failed", &[("error", &detail)]));
    remove_data();
    let exe = std::env::current_exe().map_err(|e| failed(e.to_string()))?;
    let mut window = Command::new(exe)
        .arg(FLAG)
        .arg(i18n.t("login.window_title"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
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

/// The WebView may still hold some files for a moment: what stays goes next time.
fn remove_data() {
    let _ = std::fs::remove_dir_all(data_dir());
}
