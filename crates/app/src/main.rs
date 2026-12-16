//! DeezRust: a modern desktop Deezer client.
//!
//! - [`backend`]: the boundary to the rest of DeezRust: the real Deezer, and a mock of it.
//! - [`ui`]: design system (theme, styles, widgets) and window layouts.
//! - [`pages`]: one module per page or panel.
//! - [`i18n`]: French and English strings.
//! - [`app`]: state, messages, update and the iced entry point.
//! - [`login_window`]: Deezer's login page in a WebView, in a process of its own.
//!
//! `deezrust --mock` runs on fake data, without an account, to work on the UI.
#![windows_subsystem = "windows"]

mod app;
mod backend;
mod i18n;
mod images;
mod login_window;
mod pages;
mod route;
mod ui;

use backend::deezer::DeezerBackend;
use backend::mock::MockBackend;
use backend::BackendHandle;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    if first.as_deref() == Some(login_window::FLAG) {
        let title = args.next().unwrap_or_else(|| "Deezer".to_owned());
        return login_window::run(&title).map_err(|e| anyhow::anyhow!("{e}"));
    }
    let settings = dz_core::Settings::load();
    let backend = if first.as_deref() == Some("--mock") {
        BackendHandle::new(MockBackend::default())
    } else {
        BackendHandle::new(DeezerBackend::new(settings.clone())?)
    };
    app::run(backend, settings)?;
    Ok(())
}
