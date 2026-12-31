//! DeezRust: a modern desktop Deezer client.
//!
//! - [`backend`]: the boundary to the rest of DeezRust: the real Deezer, and a mock of it.
//! - [`ui`]: design system (theme, styles, widgets) and window layouts.
//! - [`pages`]: one module per page or panel.
//! - [`i18n`]: French and English strings.
//! - [`stats`]: the listening statistics, kept on this computer only.
//! - [`app`]: state, messages, update and the iced entry point.
//! - [`login_window`]: Deezer's login page in a WebView, in a process of its own (on Linux, the
//!   `deezrust-login` executable of crates/login).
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
#[cfg(not(windows))]
mod wayland;

use backend::deezer::DeezerBackend;
use backend::mock::MockBackend;
use backend::BackendHandle;
use dz_desktop::autostart::started_minimized;
use instance::Instance;

const MOCK: &str = "--mock";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(not(windows))]
    log_to_stderr();
    #[cfg(windows)]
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

/// What happens to DeezRust itself, for the terminal or the session's journal; `DEEZRUST_LOG` is
/// its level (`debug`…). Libraries stay silent: theirs could tell what goes over the network.
#[cfg(not(windows))]
fn log_to_stderr() {
    use tracing_subscriber::filter::{LevelFilter, Targets};
    use tracing_subscriber::prelude::*;
    let wanted = std::env::var("DEEZRUST_LOG").ok();
    let level = wanted
        .and_then(|level| level.parse().ok())
        .unwrap_or(LevelFilter::INFO);
    let ours = [
        "deezrust",
        "dz_core",
        "dz_deezer",
        "dz_desktop",
        "dz_offline",
        "dz_player",
        "dz_remote",
        "dz_updater",
    ];
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(Targets::new().with_targets(ours.map(|target| (target, level))))
        .init();
}
