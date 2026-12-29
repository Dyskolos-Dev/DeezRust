//! `deezrust-login <title>`: deezer.com's login page in a WebKitGTK window, for Linux.
//!
//! DeezRust starts it from its own folder and talks to it over pipes, as it does with its login
//! window on Windows (`login_window.rs` in the app):
//!
//! - the window writes `arl <value>` on its standard output for each `arl` cookie it sees; the
//!   app tries it and keeps waiting when Deezer refuses it (visitors may get one before they
//!   log in);
//! - the app closes the window's standard input when it is done with it (or dies), and the
//!   window closes.
//!
//! It is an executable apart so that DeezRust itself does not need GTK nor WebKitGTK.
//!
//! The browsing session is private: nothing of it stays on disk, so logging out of DeezRust
//! really logs out.
use std::process::ExitCode;

#[cfg(target_os = "linux")]
mod window;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    let title = std::env::args().nth(1).unwrap_or_else(|| "Deezer".into());
    match window::run(&title) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("deezrust-login: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    eprintln!("deezrust-login is only for Linux: here, DeezRust has its own login window");
    ExitCode::FAILURE
}
