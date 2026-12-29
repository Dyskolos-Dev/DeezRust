//! Updates of DeezRust itself, on top of dz-updater: when to check, what to tell the UI, and
//! installing on exit.
use super::{lock, Shared};
use crate::backend::{BackendError, BackendEvent, BackendResult, UpdateStatus};
use dz_core::settings::{UpdateChannel, Updates as UpdateSettings};
use dz_updater::{UpdateError, UpdateInfo, Updater, Version, CHECK_INTERVAL, RETRY_INTERVAL};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

const REPOSITORY: &str = "Dyskolos-Dev/DeezRust";
/// Another GitHub, for a build that tries an update out (packaging/README.md). Fixed when
/// compiling: what people run always asks the real one.
const API: Option<&str> = option_env!("DEEZRUST_UPDATE_API");

pub struct Updates {
    shared: Arc<Shared>,
    updater: Updater,
    status: Mutex<UpdateStatus>,
    /// The last version found.
    offered: Mutex<Option<UpdateInfo>>,
    /// The version whose installer is on the disk, checked.
    ready: Mutex<Option<UpdateInfo>>,
    /// One check or download at a time.
    busy: tokio::sync::Mutex<()>,
    settings_changed: Notify,
}

impl Updates {
    pub fn new(shared: Arc<Shared>, cache_dir: PathBuf, config_dir: PathBuf) -> Self {
        let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo checks versions");
        let mut updater = Updater::new(REPOSITORY, current, UpdateChannel::Stable);
        if let Some(api) = API {
            updater = updater.with_api_base(api);
        }
        Self {
            shared,
            updater: updater.with_dirs(cache_dir, config_dir),
            status: Mutex::new(UpdateStatus::Idle),
            offered: Mutex::new(None),
            ready: Mutex::new(None),
            busy: tokio::sync::Mutex::new(()),
            settings_changed: Notify::new(),
        }
    }

    pub fn status(&self) -> UpdateStatus {
        lock(&self.status).clone()
    }

    fn set_status(&self, status: UpdateStatus) {
        lock(&self.status).clone_from(&status);
        self.shared.emit(BackendEvent::Update(status));
    }

    fn settings(&self) -> UpdateSettings {
        let settings = &self.shared.settings;
        let settings = settings.read().unwrap_or_else(|e| e.into_inner());
        settings.updates.clone()
    }

    /// Automatic checks may have been turned on: looks again now.
    pub fn settings_changed(&self) {
        self.settings_changed.notify_one();
    }

    /// Checks at start and then every few hours, as long as the settings ask for it.
    pub async fn run(self: Arc<Self>) {
        loop {
            let settings = self.settings();
            let mut wait = CHECK_INTERVAL;
            if settings.auto_check && self.check(settings.channel, false).await.is_err() {
                wait = RETRY_INTERVAL;
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.settings_changed.notified() => {}
            }
        }
    }

    /// Looks for a newer version and, when the settings say so and DeezRust can install it,
    /// downloads it. A check the user asked for also offers the version they skipped.
    pub async fn check(&self, channel: UpdateChannel, by_user: bool) -> BackendResult<()> {
        let Ok(_busy) = self.busy.try_lock() else {
            return Ok(());
        };
        self.set_status(UpdateStatus::Checking);
        self.updater.set_channel(channel);
        let found = if by_user {
            self.updater.check_ignoring_skip().await
        } else {
            self.updater.check().await
        };
        let info = match found {
            Ok(Some(info)) => info,
            Ok(None) => {
                lock(&self.offered).take();
                self.set_status(UpdateStatus::UpToDate);
                return Ok(());
            }
            Err(e) => {
                let error = self.phrase(&e);
                // The version already downloaded is still good to install.
                let ready = lock(&self.ready).clone();
                self.set_status(match ready {
                    Some(info) if !by_user => is_ready(&info),
                    _ => UpdateStatus::Failed(error.text.clone()),
                });
                return Err(error);
            }
        };
        if by_user && self.updater.skipped_version().as_ref() == Some(&info.version) {
            if let Err(e) = self.updater.clear_skipped_version() {
                tracing::debug!("the version stays skipped: {e}");
            }
        }
        *lock(&self.offered) = Some(info.clone());
        let downloaded = lock(&self.ready).as_ref().map(|r| r.version.clone());
        if downloaded.as_ref() == Some(&info.version) {
            self.set_status(is_ready(&info));
            return Ok(());
        }
        self.set_status(UpdateStatus::Available {
            version: info.version.to_string(),
            notes: info.notes.clone(),
        });
        if self.settings().auto_install && self.updater.installation().updates_itself() {
            self.fetch(&info).await?;
        }
        Ok(())
    }

    /// Downloads the version on offer.
    pub async fn download(&self) -> BackendResult<()> {
        let Ok(_busy) = self.busy.try_lock() else {
            return Ok(());
        };
        let offered = lock(&self.offered).clone();
        match offered {
            Some(info) => self.fetch(&info).await,
            None => Ok(()),
        }
    }

    async fn fetch(&self, info: &UpdateInfo) -> BackendResult<()> {
        let version = info.version.to_string();
        let mut shown = None;
        let downloaded = self.updater.download(info, |p| {
            let percent = p.percent();
            if shown != Some(percent) {
                shown = Some(percent);
                self.set_status(UpdateStatus::Downloading {
                    version: version.clone(),
                    progress: f32::from(percent) / 100.0,
                });
            }
        });
        match downloaded.await {
            Ok(_) => {
                *lock(&self.ready) = Some(info.clone());
                self.set_status(is_ready(info));
                Ok(())
            }
            Err(e) => {
                let error = self.phrase(&e);
                self.set_status(UpdateStatus::Failed(error.text.clone()));
                Err(error)
            }
        }
    }

    /// Installs the version downloaded: the app quits, and starts again by itself.
    pub fn install(&self) -> BackendResult<()> {
        self.updater.apply().map_err(|e| self.phrase(&e))?;
        // Not twice.
        lock(&self.ready).take();
        self.shared.emit(BackendEvent::Quit);
        Ok(())
    }

    pub fn skip(&self) -> BackendResult<()> {
        let Some(info) = lock(&self.offered).take() else {
            return Ok(());
        };
        let skipped = self.updater.skip_version(&info.version);
        skipped.map_err(|e| self.phrase(&e))?;
        self.set_status(UpdateStatus::UpToDate);
        Ok(())
    }

    /// The version to install as the app quits: downloaded, wanted, and with the user's accord.
    fn due_on_exit(&self) -> Option<Version> {
        let ready = lock(&self.ready).as_ref()?.version.clone();
        let wanted = self.updater.skipped_version().as_ref() != Some(&ready);
        (self.settings().auto_install && wanted).then_some(ready)
    }

    pub fn shutdown(&self) {
        let Some(version) = self.due_on_exit() else {
            return;
        };
        if cfg!(debug_assertions) {
            tracing::info!("a development build leaves version {version} alone");
            return;
        }
        let installed = self.updater.apply_on_exit();
        match installed.and_then(|()| self.updater.run_exit_hook()) {
            Ok(_) => tracing::info!("installing version {version}"),
            Err(e) => tracing::warn!("version {version} not installed: {e}"),
        }
    }

    fn phrase(&self, e: &UpdateError) -> BackendError {
        tracing::debug!("update: {e}");
        BackendError::new(match e {
            UpdateError::Http(_) => self.shared.i18n().t("updates.unreachable").to_owned(),
            UpdateError::Replace(e) => {
                let i18n = self.shared.i18n();
                i18n.tf("updates.not_replaced", &[("error", &e.to_string())])
            }
            UpdateError::Relaunch(_) => self.shared.i18n().t("updates.not_started").to_owned(),
            e => e.to_string(),
        })
    }
}

fn is_ready(info: &UpdateInfo) -> UpdateStatus {
    UpdateStatus::Ready {
        version: info.version.to_string(),
        notes: info.notes.clone(),
    }
}

#[cfg(test)]
impl Updates {
    /// The same, against another GitHub, as on Windows.
    pub fn with_api(mut self, url: &str) -> Self {
        let updater = self.updater.with_api_base(url);
        self.updater = updater.with_installation(dz_updater::Installation::Setup);
        self
    }

    pub fn due(&self) -> Option<String> {
        self.due_on_exit().map(|v| v.to_string())
    }
}
