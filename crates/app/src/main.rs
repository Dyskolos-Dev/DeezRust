//! DeezRust: a modern desktop Deezer client.
//!
//! - [`backend`]: the boundary to the rest of DeezRust, and a mock of it.
//! - [`ui`]: design system (theme, styles, widgets) and window layouts.
//! - [`pages`]: one module per page or panel.
//! - [`i18n`]: French and English strings.
//! - [`app`]: state, messages, update and the iced entry point.
#![windows_subsystem = "windows"]

mod app;
mod backend;
mod i18n;
mod images;
mod pages;
mod route;
mod ui;

fn main() -> iced::Result {
    app::run()
}
