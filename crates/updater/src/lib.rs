//! dz-updater: automatic updates that follow the GitHub releases.
//!
//! How a new version is installed depends on this copy ([`Installation`]): on Windows its installer
//! runs silently, on Linux the new AppImage takes the place of the running one. The other ways to
//! install DeezRust on Linux only get to know that there is a new version.
//!
//! ```no_run
//! # async fn demo() -> dz_updater::Result<()> {
//! use dz_updater::{Updater, UpdateStatus};
//! let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
//! let updater = Updater::new("Dyskolos-Dev/DeezRust", current, Default::default());
//! if let Some(info) = updater.check().await? {
//!     updater.download(&info, |p| println!("{} %", p.percent())).await?;
//!     updater.apply()?; // installs it, then asks the app to exit
//! }
//! # Ok(()) }
//! ```
//!
//! The UI follows [`Updater::subscribe`] (a `tokio::sync::watch` of [`UpdateStatus`]).
//! [`Updater::run_background`] checks at start and every 6 h, honouring `Updates.auto_check`;
//! with `Updates.auto_install` it also downloads and schedules the install for when the app quits
//! (call [`Updater::run_exit_hook`] on shutdown).

mod checksum;
mod error;
mod install;
mod release;
mod skip;
mod updater;

pub use checksum::{parse_sha256sums, sha256_file, verify_file};
pub use error::{Result, UpdateError};
pub use install::Installation;
pub use release::{
    parse_version, select_release, Asset, GithubAsset, GithubRelease, UpdateInfo, CHECKSUMS_ASSET,
};
pub use semver::Version;
pub use updater::{
    BackgroundChecker, DownloadProgress, UpdateStatus, Updater, CHECK_INTERVAL, RETRY_INTERVAL,
    SILENT_ARGS,
};
