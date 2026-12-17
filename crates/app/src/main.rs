//! DeezRust: a modern desktop Deezer client.
//!
//! - [`backend`]: the boundary to the rest of DeezRust: the real Deezer, and a mock of it.
//! - [`ui`]: design system (theme, styles, widgets) and window layouts.
//! - [`pages`]: one module per page or panel.
//! - [`i18n`]: French and English strings.
//! - [`stats`]: the listening statistics, kept on this computer only.
//! - [`app`]: state, messages, update and the iced entry point.
//! - [`login_window`]: Deezer's login page in a WebView, in a process of its own.
//! - [`desktop`]: Discord, tray, media keys, shortcuts, notifications, starting with Windows.
//! - [`instance`]: a second start shows the window of the first.
//!
//! `deezrust --mock` runs on fake data, without an account, to work on the UI;
//! `deezrust --minimized` (how Windows starts it) stays out of the way.
#![windows_subsystem = "windows"]

mod app;
mod backdrop;
mod backend;
mod desktop;
mod i18n;
mod images;
mod instance;
mod login_window;
mod metered;
mod pages;
mod route;
mod stats;
mod ui;

use backend::deezer::DeezerBackend;
use backend::mock::MockBackend;
use backend::BackendHandle;
use dz_desktop::autostart::started_minimized;
use instance::Instance;

const MOCK: &str = "--mock";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(login_window::FLAG) {
        let title = args.get(1).map_or("Deezer", String::as_str);
        return login_window::run(title).map_err(|e| anyhow::anyhow!("{e}"));
    }
    let mock = args.iter().any(|a| a == MOCK);
    // The fake one can run next to the real one.
    let name = if mock { "DeezRust-mock" } else { "DeezRust" };
    let Some(instance) = Instance::acquire(name) else {
        return Ok(());
    };
    let settings = dz_core::Settings::load();
    let backend = if mock {
        BackendHandle::new(MockBackend::default())
    } else {
        BackendHandle::new(DeezerBackend::new(settings.clone())?)
    };
    let minimized = settings.system.start_minimized || started_minimized(&args);
    app::run(backend, settings, instance, minimized)?;
    Ok(())
}
