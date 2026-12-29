use crate::checksum::{self, parse_sha256sums, to_hex};
use crate::error::{Result, UpdateError};
use crate::install::{self, Installation};
use crate::release::{select_release, GithubRelease, UpdateInfo};
use crate::skip;
use dz_core::settings::{UpdateChannel, Updates};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

/// Delay between two background checks.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Delay before retrying after a failed background check.
pub const RETRY_INTERVAL: Duration = Duration::from_secs(15 * 60);

/// Inno Setup switches of an unattended upgrade; the installer then relaunches the app.
pub const SILENT_ARGS: [&str; 4] = [
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/CLOSEAPPLICATIONS",
];
/// Added for an install done after the user quit the app: do not start it again.
const NO_RELAUNCH_ARG: &str = "/NORELAUNCH=1";

const API_BASE: &str = "https://api.github.com";
const USER_AGENT: &str = "DeezRust-Updater";
const API_TIMEOUT: Duration = Duration::from_secs(30);

/// What the UI shows.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateStatus {
    /// Nothing checked yet.
    Idle,
    Checking,
    UpToDate,
    Available(UpdateInfo),
    /// Download progress, 0..=100.
    Downloading(u8),
    /// Downloaded and verified; [`Updater::apply`] installs it.
    ReadyToInstall(UpdateInfo),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    /// `None` when the server gave no length and the release no asset size.
    pub total: Option<u64>,
}

impl DownloadProgress {
    /// 0..=100 (0 while the total is unknown).
    pub fn percent(&self) -> u8 {
        match self.total {
            Some(t) if t > 0 => (self.downloaded.saturating_mul(100) / t).min(100) as u8,
            _ => 0,
        }
    }
}

/// Last `releases` answer with its ETag, kept on disk so that `If-None-Match` survives restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleaseCache {
    etag: Option<String>,
    releases: Vec<GithubRelease>,
}

#[derive(Debug, Clone)]
struct Downloaded {
    info: UpdateInfo,
    installer: PathBuf,
    /// Its SHA-256.
    digest: String,
}

type ExitHandler = Arc<dyn Fn() + Send + Sync>;

pub struct Updater {
    repo: String,
    current: Version,
    installation: Installation,
    api_base: String,
    cache_dir: PathBuf,
    config_dir: PathBuf,
    client: reqwest::Client,
    exit_handler: Option<ExitHandler>,
    channel: Mutex<UpdateChannel>,
    status: watch::Sender<UpdateStatus>,
    release_cache: Mutex<Option<ReleaseCache>>,
    blocked_until: Mutex<Option<SystemTime>>,
    downloaded: Mutex<Option<Downloaded>>,
    install_on_exit: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Updater {
    /// `repo` is `owner/name`; `current` is normally `CARGO_PKG_VERSION`.
    /// Downloads go under `dz_core::paths::cache_dir()/updates`, the skipped version under
    /// `dz_core::paths::config_dir()`.
    pub fn new(repo: impl Into<String>, current: Version, channel: UpdateChannel) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            repo: repo.into(),
            current,
            installation: Installation::detect(),
            api_base: API_BASE.to_string(),
            cache_dir: dz_core::paths::cache_dir().join("updates"),
            config_dir: dz_core::paths::config_dir(),
            client,
            exit_handler: None,
            channel: Mutex::new(channel),
            status: watch::channel(UpdateStatus::Idle).0,
            release_cache: Mutex::new(None),
            blocked_until: Mutex::new(None),
            downloaded: Mutex::new(None),
            install_on_exit: Mutex::new(false),
        }
    }

    /// Point at another GitHub API (tests, GitHub Enterprise).
    pub fn with_api_base(mut self, base: impl Into<String>) -> Self {
        self.api_base = base.into().trim_end_matches('/').to_string();
        self
    }

    /// Override where downloads/ETag cache (`cache_dir`) and the skipped version (`config_dir`) live.
    pub fn with_dirs(mut self, cache_dir: PathBuf, config_dir: PathBuf) -> Self {
        self.cache_dir = cache_dir;
        self.config_dir = config_dir;
        self
    }

    /// Install as this one would, rather than as the running program was.
    pub fn with_installation(mut self, installation: Installation) -> Self {
        self.installation = installation;
        self
    }

    /// Called by [`Updater::apply`] once the installer is running, or the new version waits to
    /// start: the app must quit now.
    pub fn with_exit_handler(mut self, handler: impl Fn() + Send + Sync + 'static) -> Self {
        self.exit_handler = Some(Arc::new(handler));
        self
    }

    pub fn current_version(&self) -> &Version {
        &self.current
    }

    pub fn installation(&self) -> &Installation {
        &self.installation
    }

    pub fn channel(&self) -> UpdateChannel {
        *lock(&self.channel)
    }

    pub fn set_channel(&self, channel: UpdateChannel) {
        *lock(&self.channel) = channel;
    }

    pub fn status(&self) -> UpdateStatus {
        self.status.borrow().clone()
    }

    /// Receiver notified at every status change.
    pub fn subscribe(&self) -> watch::Receiver<UpdateStatus> {
        self.status.subscribe()
    }

    fn set_status(&self, status: UpdateStatus) {
        self.status.send_replace(status);
    }

    // ---- skip this version -------------------------------------------------------------

    pub fn skipped_version(&self) -> Option<Version> {
        skip::read(&self.config_dir)
    }

    /// Never offer `version` again (a newer one is still offered).
    pub fn skip_version(&self, version: &Version) -> Result<()> {
        skip::write(&self.config_dir, version)?;
        if matches!(&*self.status.borrow(), UpdateStatus::Available(i) if i.version == *version) {
            self.set_status(UpdateStatus::UpToDate);
        }
        Ok(())
    }

    pub fn clear_skipped_version(&self) -> Result<()> {
        Ok(skip::clear(&self.config_dir)?)
    }

    // ---- check ---------------------------------------------------------------------------

    /// Look for a newer release for the current channel, ignoring a skipped version.
    /// Updates [`Updater::status`].
    pub async fn check(&self) -> Result<Option<UpdateInfo>> {
        self.check_inner(true).await
    }

    /// Like [`Updater::check`] but also offers the skipped version (a user-triggered check).
    pub async fn check_ignoring_skip(&self) -> Result<Option<UpdateInfo>> {
        self.check_inner(false).await
    }

    async fn check_inner(&self, honour_skip: bool) -> Result<Option<UpdateInfo>> {
        self.set_status(UpdateStatus::Checking);
        let found = match self.fetch_releases().await {
            Ok(releases) => {
                select_release(&releases, &self.current, self.channel(), &self.installation)
            }
            Err(e) => {
                self.set_status(UpdateStatus::Error(e.to_string()));
                return Err(e);
            }
        };
        let found =
            found.filter(|i| !(honour_skip && self.skipped_version().as_ref() == Some(&i.version)));
        match &found {
            Some(info) => {
                let ready = lock(&self.downloaded)
                    .as_ref()
                    .is_some_and(|d| d.info.version == info.version);
                self.set_status(if ready {
                    UpdateStatus::ReadyToInstall(info.clone())
                } else {
                    UpdateStatus::Available(info.clone())
                });
            }
            None => self.set_status(UpdateStatus::UpToDate),
        }
        Ok(found)
    }

    fn cache_file(&self) -> PathBuf {
        self.cache_dir.join("releases.json")
    }

    fn load_cache(&self) -> Option<ReleaseCache> {
        let mut slot = lock(&self.release_cache);
        if slot.is_none() {
            *slot = std::fs::read_to_string(self.cache_file())
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok());
        }
        slot.clone()
    }

    fn store_cache(&self, cache: ReleaseCache) {
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&self.cache_dir)?;
            std::fs::write(
                self.cache_file(),
                serde_json::to_vec(&cache).map_err(std::io::Error::other)?,
            )
        };
        if let Err(e) = write() {
            tracing::debug!("could not persist the releases cache: {e}");
        }
        *lock(&self.release_cache) = Some(cache);
    }

    async fn fetch_releases(&self) -> Result<Vec<GithubRelease>> {
        if let Some(until) = *lock(&self.blocked_until) {
            if let Ok(wait) = until.duration_since(SystemTime::now()) {
                return Err(UpdateError::RateLimited { retry_after: wait });
            }
        }
        let cached = self.load_cache();
        let url = format!("{}/repos/{}/releases?per_page=30", self.api_base, self.repo);
        let mut req = self
            .client
            .get(url)
            .timeout(API_TIMEOUT)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(etag) = cached.as_ref().and_then(|c| c.etag.as_deref()) {
            req = req.header("If-None-Match", etag);
        }
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let wait = rate_limit_wait(resp.headers());

        match status {
            304 => cached
                .map(|c| c.releases)
                .ok_or_else(|| UpdateError::Parse("304 answer but nothing cached".into())),
            200 => {
                // Quota used up: stay quiet until it resets instead of earning a 403.
                if let Some(w) = wait
                    .filter(|_| header_str(resp.headers(), "x-ratelimit-remaining") == Some("0"))
                {
                    *lock(&self.blocked_until) = Some(SystemTime::now() + w);
                }
                let etag = header_str(resp.headers(), "etag").map(str::to_string);
                let releases: Vec<GithubRelease> = resp
                    .json()
                    .await
                    .map_err(|e| UpdateError::Parse(e.to_string()))?;
                self.store_cache(ReleaseCache {
                    etag,
                    releases: releases.clone(),
                });
                Ok(releases)
            }
            403 | 429 => {
                let retry_after = wait.or((status == 429).then_some(Duration::from_secs(60)));
                match retry_after {
                    Some(retry_after) => {
                        *lock(&self.blocked_until) = Some(SystemTime::now() + retry_after);
                        Err(UpdateError::RateLimited { retry_after })
                    }
                    None => Err(UpdateError::Status(status)),
                }
            }
            other => Err(UpdateError::Status(other)),
        }
    }

    // ---- download ------------------------------------------------------------------------

    /// Download the installer of `info` to the cache dir and verify it against `SHA256SUMS`.
    /// Returns the path of the verified installer; [`Updater::status`] becomes
    /// `Downloading(pct)` then `ReadyToInstall`. A file already downloaded and valid is reused.
    /// Refused when the user is the one who installs new versions.
    pub async fn download(
        &self,
        info: &UpdateInfo,
        progress: impl FnMut(DownloadProgress),
    ) -> Result<PathBuf> {
        if !self.installation.updates_itself() {
            return Err(UpdateError::ByHand);
        }
        self.set_status(UpdateStatus::Downloading(0));
        match self.download_inner(info, progress).await {
            Ok((path, digest)) => {
                *lock(&self.downloaded) = Some(Downloaded {
                    info: info.clone(),
                    installer: path.clone(),
                    digest,
                });
                self.prune_downloads(&info.version);
                self.set_status(UpdateStatus::ReadyToInstall(info.clone()));
                Ok(path)
            }
            Err(e) => {
                self.set_status(UpdateStatus::Error(e.to_string()));
                Err(e)
            }
        }
    }

    async fn download_inner(
        &self,
        info: &UpdateInfo,
        mut progress: impl FnMut(DownloadProgress),
    ) -> Result<(PathBuf, String)> {
        let sums_asset = info
            .checksums
            .as_ref()
            .ok_or_else(|| UpdateError::MissingChecksums(info.tag.clone()))?;
        let sums = self
            .client
            .get(&sums_asset.url)
            .timeout(API_TIMEOUT)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        let name = &info.installer.name;
        let expected = parse_sha256sums(&sums)
            .remove(name)
            .ok_or_else(|| UpdateError::ChecksumEntryMissing(name.clone()))?;

        let dir = self.cache_dir.join(info.version.to_string());
        tokio::fs::create_dir_all(&dir).await?;
        let target = dir.join(name);

        // Already there and intact (e.g. downloaded by a previous run)?
        if target.is_file() {
            let existing = target.clone();
            let actual = tokio::task::spawn_blocking(move || checksum::sha256_file(&existing))
                .await
                .map_err(std::io::Error::other)??;
            if checksum::check_digest(name, &expected, &actual).is_ok() {
                let size = std::fs::metadata(&target)?.len();
                progress(DownloadProgress {
                    downloaded: size,
                    total: Some(size),
                });
                return Ok((target, expected));
            }
        }

        let part = dir.join(format!("{name}.part"));
        let result = self
            .stream_to(
                &info.installer.url,
                info.installer.size,
                &part,
                &mut progress,
            )
            .await;
        let actual = match result {
            Ok(hash) => hash,
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(e);
            }
        };
        if let Err(e) = checksum::check_digest(name, &expected, &actual) {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
        tokio::fs::rename(&part, &target).await?;
        Ok((target, expected))
    }

    /// Stream `url` into `dest`; returns the SHA-256 (hex) of what was written.
    async fn stream_to(
        &self,
        url: &str,
        expected_size: u64,
        dest: &Path,
        progress: &mut impl FnMut(DownloadProgress),
    ) -> Result<String> {
        let mut resp = self.client.get(url).send().await?.error_for_status()?;
        let total = resp
            .content_length()
            .or((expected_size > 0).then_some(expected_size));
        let mut file = tokio::fs::File::create(dest).await?;
        let mut hasher = Sha256::new();
        let mut downloaded = 0u64;
        let mut last_pct = None;
        while let Some(chunk) = resp.chunk().await? {
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;
            let p = DownloadProgress { downloaded, total };
            progress(p);
            let pct = p.percent();
            if last_pct != Some(pct) {
                last_pct = Some(pct);
                self.set_status(UpdateStatus::Downloading(pct));
            }
        }
        file.flush().await?;
        Ok(to_hex(&hasher.finalize()))
    }

    /// Keep only the download folder of `keep`; older installers are useless.
    fn prune_downloads(&self, keep: &Version) {
        let Ok(entries) = std::fs::read_dir(&self.cache_dir) else {
            return;
        };
        let keep = keep.to_string();
        for entry in entries.flatten() {
            if entry.path().is_dir() && entry.file_name().to_string_lossy() != keep {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    // ---- install -------------------------------------------------------------------------

    /// Path of the verified installer, once [`Updater::download`] succeeded.
    pub fn downloaded_installer(&self) -> Option<PathBuf> {
        lock(&self.downloaded).as_ref().map(|d| d.installer.clone())
    }

    /// Install the downloaded version, then call the exit handler: the app must quit, and starts
    /// again by itself. On Windows, the installer runs silently and detached, and waits for the app
    /// to end; an AppImage is replaced right away.
    pub fn apply(&self) -> Result<()> {
        self.install(true)?;
        *lock(&self.install_on_exit) = false;
        if let Some(handler) = &self.exit_handler {
            handler();
        }
        Ok(())
    }

    /// `auto_install` mode: install when the app quits. Call [`Updater::run_exit_hook`] on shutdown.
    pub fn apply_on_exit(&self) -> Result<()> {
        if self.downloaded_installer().is_none() {
            return Err(UpdateError::NothingToInstall);
        }
        *lock(&self.install_on_exit) = true;
        Ok(())
    }

    pub fn is_install_on_exit_scheduled(&self) -> bool {
        *lock(&self.install_on_exit)
    }

    /// To call once while the app shuts down: installs the new version if
    /// [`Updater::apply_on_exit`] was requested, without starting it. Returns whether it did.
    pub fn run_exit_hook(&self) -> Result<bool> {
        let scheduled = std::mem::take(&mut *lock(&self.install_on_exit));
        if !scheduled || self.downloaded_installer().is_none() {
            return Ok(false);
        }
        self.install(false)?;
        Ok(true)
    }

    fn install(&self, start_again: bool) -> Result<()> {
        let downloaded = lock(&self.downloaded).clone();
        let new = downloaded.ok_or(UpdateError::NothingToInstall)?;
        match &self.installation {
            Installation::Setup => launch_installer(&new.installer, &installer_args(!start_again)),
            Installation::AppImage(file) => {
                install::replace(file, &new.installer, &new.digest)?;
                if start_again {
                    install::start_after_us(file)?;
                }
                Ok(())
            }
            Installation::ReadOnlyAppImage(_) | Installation::Package => Err(UpdateError::ByHand),
        }
    }

    // ---- background ----------------------------------------------------------------------

    /// One background iteration: nothing when `auto_check` is off, otherwise check on the
    /// configured channel and, with `auto_install`, download the update and schedule its
    /// installation for when the app quits.
    pub async fn run_cycle(&self, updates: &Updates) -> Result<Option<UpdateInfo>> {
        if !updates.auto_check {
            return Ok(None);
        }
        self.set_channel(updates.channel);
        let found = self.check().await?;
        let install = updates.auto_install && self.installation.updates_itself();
        if let (Some(info), true) = (&found, install) {
            self.download(info, |_| {}).await?;
            self.apply_on_exit()?;
        }
        Ok(found)
    }

    /// Check at start and every [`CHECK_INTERVAL`]. `settings` is read before each iteration, so
    /// toggling `auto_check` or changing the channel takes effect without a restart.
    /// Needs a running tokio runtime. Dropping the returned handle stops the task.
    pub fn run_background(
        self: &Arc<Self>,
        settings: impl Fn() -> Updates + Send + 'static,
    ) -> BackgroundChecker {
        self.run_background_every(CHECK_INTERVAL, settings)
    }

    pub fn run_background_every(
        self: &Arc<Self>,
        interval: Duration,
        settings: impl Fn() -> Updates + Send + 'static,
    ) -> BackgroundChecker {
        let this = Arc::clone(self);
        let handle = tokio::spawn(async move {
            loop {
                let wait = match this.run_cycle(&settings()).await {
                    Ok(_) => interval,
                    Err(e) => {
                        tracing::warn!("update check failed: {e}");
                        interval.min(RETRY_INTERVAL)
                    }
                };
                tokio::time::sleep(wait).await;
            }
        });
        BackgroundChecker { handle }
    }
}

/// Handle of the periodic check task; aborts it when dropped.
pub struct BackgroundChecker {
    handle: tokio::task::JoinHandle<()>,
}

impl BackgroundChecker {
    pub fn stop(self) {}
}

impl Drop for BackgroundChecker {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

fn installer_args(on_exit: bool) -> Vec<&'static str> {
    let mut args = SILENT_ARGS.to_vec();
    if on_exit {
        args.push(NO_RELAUNCH_ARG);
    }
    args
}

fn launch_installer(installer: &Path, args: &[&str]) -> Result<()> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(installer);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    // Not waited on: the installer outlives us on purpose.
    drop(cmd.spawn().map_err(UpdateError::Launch)?);
    Ok(())
}

fn header_str<'a>(headers: &'a reqwest::header::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

/// How long GitHub asks us to wait: `Retry-After`, else until `X-RateLimit-Reset` when the
/// quota is exhausted.
fn rate_limit_wait(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    if let Some(secs) =
        header_str(headers, "retry-after").and_then(|v| v.trim().parse::<u64>().ok())
    {
        return Some(Duration::from_secs(secs.max(1)));
    }
    if header_str(headers, "x-ratelimit-remaining") != Some("0") {
        return None;
    }
    let reset: u64 = header_str(headers, "x-ratelimit-reset")?
        .trim()
        .parse()
        .ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(Duration::from_secs(reset.saturating_sub(now).max(1)))
}

#[cfg(test)]
mod tests;
