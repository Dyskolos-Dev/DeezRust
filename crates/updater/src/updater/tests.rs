//! Offline tests: a tiny local HTTP server plays GitHub.
use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone)]
struct Req {
    path: String,
    headers: Vec<(String, String)>,
}

impl Req {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Resp {
    fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: vec![],
            body: body.into(),
        }
    }
    fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
}

struct Server {
    base: String,
    requests: Arc<Mutex<Vec<Req>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop.
        let _ = TcpStream::connect(self.base.trim_start_matches("http://"));
    }
}

impl Server {
    fn requests(&self) -> Vec<Req> {
        lock(&self.requests).clone()
    }
    fn count(&self, path_prefix: &str) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.path.starts_with(path_prefix))
            .count()
    }
}

/// Binds inside the ports reserved for this worker when HANGAR_PORT_BASE is set.
fn bind() -> TcpListener {
    if let Some(base) = std::env::var("HANGAR_PORT_BASE")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
    {
        for port in base..base + 20 {
            if let Ok(l) = TcpListener::bind(("127.0.0.1", port)) {
                return l;
            }
        }
    }
    TcpListener::bind("127.0.0.1:0").unwrap()
}

fn start(handler: impl Fn(&Req, &str) -> Resp + Send + Sync + 'static) -> Server {
    let listener = bind();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (reqs, stp, b) = (requests.clone(), stop.clone(), base.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stp.load(Ordering::SeqCst) {
                break;
            }
            let Ok(mut stream) = stream else { continue };
            let mut raw = Vec::new();
            let mut buf = [0u8; 2048];
            while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
                }
            }
            let text = String::from_utf8_lossy(&raw).to_string();
            let mut lines = text.split("\r\n");
            let path = lines
                .next()
                .and_then(|l| l.split(' ').nth(1))
                .unwrap_or("")
                .to_string();
            let headers = lines
                .take_while(|l| !l.is_empty())
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .collect();
            let req = Req { path, headers };
            lock(&reqs).push(req.clone());
            let resp = handler(&req, &b);
            let mut out = format!(
                "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                resp.status,
                resp.body.len()
            );
            for (k, v) in &resp.headers {
                out.push_str(&format!("{k}: {v}\r\n"));
            }
            out.push_str("\r\n");
            let _ = stream.write_all(out.as_bytes());
            let _ = stream.write_all(&resp.body);
        }
    });
    Server {
        base,
        requests,
        stop,
    }
}

const INSTALLER: &[u8] = b"pretend this is an installer";
const INSTALLER_NAME: &str = "DeezRust-Setup-0.2.0-x64.exe";

fn sha(data: &[u8]) -> String {
    to_hex(&Sha256::digest(data))
}

fn releases_json(base: &str, with_sums: bool) -> String {
    let sums = if with_sums {
        format!(
            r#",{{"name":"SHA256SUMS","browser_download_url":"{base}/dl/SHA256SUMS","size":100}}"#
        )
    } else {
        String::new()
    };
    format!(
        r#"[
          {{"tag_name":"v0.3.0-beta.1","prerelease":true,"body":"beta","published_at":"2026-03-01T00:00:00Z","assets":[
            {{"name":"DeezRust-Setup-0.3.0-beta.1-x64.exe","browser_download_url":"{base}/dl/beta","size":1}}]}},
          {{"tag_name":"v0.2.0","prerelease":false,"body":"notes","published_at":"2026-02-01T00:00:00Z","assets":[
            {{"name":"{INSTALLER_NAME}","browser_download_url":"{base}/dl/installer","size":{}}}{sums}]}}
        ]"#,
        INSTALLER.len()
    )
}

/// Serves releases (ETag "v1"), `SHA256SUMS` built from `sums_for` and the installer bytes.
fn github(sums_for: &'static [u8], with_sums: bool) -> Server {
    start(move |req, base| {
        if req
            .path
            .starts_with("/repos/Dyskolos-Dev/DeezRust/releases")
        {
            if req.header("if-none-match") == Some("\"v1\"") {
                return Resp::new(304, "").header("ETag", "\"v1\"");
            }
            return Resp::new(200, releases_json(base, with_sums)).header("ETag", "\"v1\"");
        }
        match req.path.as_str() {
            "/dl/SHA256SUMS" => Resp::new(200, format!("{}  {INSTALLER_NAME}\n", sha(sums_for))),
            "/dl/installer" => Resp::new(200, INSTALLER),
            _ => Resp::new(404, ""),
        }
    })
}

struct Fixture {
    updater: Updater,
    _dir: tempfile::TempDir,
}

fn updater(server: &Server, current: &str, channel: UpdateChannel) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let u = Updater::new(
        "Dyskolos-Dev/DeezRust",
        Version::parse(current).unwrap(),
        channel,
    )
    .with_api_base(server.base.clone())
    .with_installation(Installation::Setup)
    .with_dirs(dir.path().join("cache"), dir.path().join("config"));
    Fixture {
        updater: u,
        _dir: dir,
    }
}

#[tokio::test]
async fn check_selects_per_channel_and_sends_headers() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let info = f.updater.check().await.unwrap().unwrap();
    assert_eq!(info.version, Version::new(0, 2, 0));
    assert_eq!(info.notes, "notes");
    assert_eq!(f.updater.status(), UpdateStatus::Available(info));

    let req = &server.requests()[0];
    assert_eq!(req.header("user-agent"), Some("DeezRust-Updater"));
    assert!(req.header("accept").unwrap().contains("github"));

    f.updater.set_channel(UpdateChannel::Beta);
    let info = f.updater.check().await.unwrap().unwrap();
    assert_eq!(info.version, Version::parse("0.3.0-beta.1").unwrap());
}

#[tokio::test]
async fn up_to_date_status() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.2.0", UpdateChannel::Stable);
    assert!(f.updater.check().await.unwrap().is_none());
    assert_eq!(f.updater.status(), UpdateStatus::UpToDate);
}

#[tokio::test]
async fn etag_is_sent_back_and_survives_restarts() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    f.updater.check().await.unwrap();
    // Second check: 304, still resolved from the cache.
    assert!(f.updater.check().await.unwrap().is_some());
    let reqs = server.requests();
    assert_eq!(reqs[0].header("if-none-match"), None);
    assert_eq!(reqs[1].header("if-none-match"), Some("\"v1\""));

    // A fresh Updater on the same cache dir starts with the ETag.
    let again = Updater::new(
        "Dyskolos-Dev/DeezRust",
        Version::new(0, 1, 0),
        UpdateChannel::Stable,
    )
    .with_api_base(server.base.clone())
    .with_installation(Installation::Setup)
    .with_dirs(f.updater.cache_dir.clone(), f.updater.config_dir.clone());
    assert!(again.check().await.unwrap().is_some());
    assert_eq!(server.requests()[2].header("if-none-match"), Some("\"v1\""));
}

#[tokio::test]
async fn rate_limit_is_honoured_without_more_requests() {
    let reset = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 600;
    let server = start(move |_, _| {
        Resp::new(403, "{}")
            .header("X-RateLimit-Remaining", "0")
            .header("X-RateLimit-Reset", &reset.to_string())
    });
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let err = f.updater.check().await.unwrap_err();
    match err {
        UpdateError::RateLimited { retry_after } => {
            assert!(
                retry_after > Duration::from_secs(500) && retry_after <= Duration::from_secs(600)
            )
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(f.updater.status(), UpdateStatus::Error(_)));
    assert!(matches!(
        f.updater.check().await,
        Err(UpdateError::RateLimited { .. })
    ));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn plain_403_is_a_status_error() {
    let server = start(|_, _| Resp::new(403, "{}"));
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    assert!(matches!(
        f.updater.check().await,
        Err(UpdateError::Status(403))
    ));
}

#[tokio::test]
async fn skipped_version_is_not_offered_until_forced() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let info = f.updater.check().await.unwrap().unwrap();
    f.updater.skip_version(&info.version).unwrap();
    assert_eq!(f.updater.status(), UpdateStatus::UpToDate);
    assert_eq!(f.updater.skipped_version(), Some(info.version.clone()));
    assert!(f.updater.check().await.unwrap().is_none());
    assert_eq!(f.updater.status(), UpdateStatus::UpToDate);
    assert!(f.updater.check_ignoring_skip().await.unwrap().is_some());
    f.updater.clear_skipped_version().unwrap();
    assert!(f.updater.check().await.unwrap().is_some());
}

#[tokio::test]
async fn download_verifies_and_reports_progress() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let info = f.updater.check().await.unwrap().unwrap();
    let mut seen = Vec::new();
    let path = f
        .updater
        .download(&info, |p| seen.push(p.percent()))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), INSTALLER);
    assert_eq!(seen.last(), Some(&100));
    assert_eq!(f.updater.downloaded_installer(), Some(path));
    assert_eq!(
        f.updater.status(),
        UpdateStatus::ReadyToInstall(info.clone())
    );

    // A second download reuses the verified file.
    f.updater.download(&info, |_| {}).await.unwrap();
    assert_eq!(server.count("/dl/installer"), 1);
}

#[tokio::test]
async fn download_rejects_a_checksum_mismatch_and_leaves_nothing() {
    let server = github(b"something else", true);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let info = f.updater.check().await.unwrap().unwrap();
    let err = f.updater.download(&info, |_| {}).await.unwrap_err();
    assert!(matches!(err, UpdateError::ChecksumMismatch { .. }));
    assert!(matches!(f.updater.status(), UpdateStatus::Error(_)));
    assert!(f.updater.downloaded_installer().is_none());
    let dir = f.updater.cache_dir.join("0.2.0");
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    assert!(matches!(
        f.updater.apply(),
        Err(UpdateError::NothingToInstall)
    ));
}

#[tokio::test]
async fn download_needs_a_checksum_asset() {
    let server = github(INSTALLER, false);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let info = f.updater.check().await.unwrap().unwrap();
    assert!(matches!(
        f.updater.download(&info, |_| {}).await,
        Err(UpdateError::MissingChecksums(_))
    ));
    assert_eq!(server.count("/dl/installer"), 0);
}

#[tokio::test]
async fn cycle_does_nothing_when_auto_check_is_off() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let updates = Updates {
        auto_check: false,
        ..Updates::default()
    };
    assert!(f.updater.run_cycle(&updates).await.unwrap().is_none());
    assert!(server.requests().is_empty());
    assert_eq!(f.updater.status(), UpdateStatus::Idle);
}

#[tokio::test]
async fn cycle_with_auto_install_downloads_and_schedules_for_exit() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.1.0", UpdateChannel::Beta);
    let updates = Updates {
        auto_check: true,
        auto_install: true,
        channel: UpdateChannel::Stable,
    };
    let info = f.updater.run_cycle(&updates).await.unwrap().unwrap();
    assert_eq!(info.version, Version::new(0, 2, 0));
    assert!(f.updater.downloaded_installer().is_some());
    assert!(f.updater.is_install_on_exit_scheduled());
    assert!(matches!(
        f.updater.status(),
        UpdateStatus::ReadyToInstall(_)
    ));
}

#[tokio::test]
async fn cycle_without_auto_install_only_announces() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let updates = Updates {
        auto_install: false,
        ..Updates::default()
    };
    f.updater.run_cycle(&updates).await.unwrap().unwrap();
    assert!(matches!(f.updater.status(), UpdateStatus::Available(_)));
    assert_eq!(server.count("/dl/"), 0);
    assert!(!f.updater.run_exit_hook().unwrap());
}

#[tokio::test]
async fn background_checker_checks_at_start() {
    let server = github(INSTALLER, true);
    let f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let updater = Arc::new(f.updater);
    let mut rx = updater.subscribe();
    let updates = Updates {
        auto_install: false,
        ..Updates::default()
    };
    let handle = updater.run_background(move || updates.clone());
    tokio::time::timeout(Duration::from_secs(10), async {
        while !matches!(&*rx.borrow_and_update(), UpdateStatus::Available(_)) {
            rx.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    handle.stop();
}

#[test]
fn installer_args_are_silent_and_exit_mode_does_not_relaunch() {
    let normal = installer_args(false);
    for a in ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"] {
        assert!(normal.contains(&a));
    }
    assert!(!normal.contains(&NO_RELAUNCH_ARG));
    assert!(installer_args(true).contains(&NO_RELAUNCH_ARG));
}

#[test]
fn exit_handler_and_exit_hook_need_a_download() {
    let u = Updater::new("a/b", Version::new(0, 1, 0), UpdateChannel::Stable);
    assert!(matches!(
        u.apply_on_exit(),
        Err(UpdateError::NothingToInstall)
    ));
    assert!(!u.run_exit_hook().unwrap());
}

#[test]
fn percent_math() {
    let p = |d, t| {
        DownloadProgress {
            downloaded: d,
            total: t,
        }
        .percent()
    };
    assert_eq!(p(0, Some(200)), 0);
    assert_eq!(p(50, Some(200)), 25);
    assert_eq!(p(300, Some(200)), 100);
    assert_eq!(p(10, None), 0);
    assert_eq!(p(10, Some(0)), 0);
}

const APPIMAGE_NAME: &str = "DeezRust-0.2.0-x86_64.AppImage";

/// A release for Linux, whose AppImage is `image`.
#[cfg(target_arch = "x86_64")]
fn linux_github(image: &'static [u8]) -> Server {
    start(move |req, base| match req.path.as_str() {
        "/dl/SHA256SUMS" => Resp::new(200, format!("{}  {APPIMAGE_NAME}\n", sha(image))),
        "/dl/image" => Resp::new(200, image),
        _ => Resp::new(
            200,
            format!(
                r#"[{{"tag_name":"v0.2.0","body":"notes","assets":[
                  {{"name":"{APPIMAGE_NAME}","browser_download_url":"{base}/dl/image"}},
                  {{"name":"SHA256SUMS","browser_download_url":"{base}/dl/SHA256SUMS"}}]}}]"#
            ),
        ),
    })
}

#[cfg(target_arch = "x86_64")]
#[tokio::test]
async fn an_appimage_is_replaced_on_exit_under_the_name_it_has() {
    let server = linux_github(b"the new image");
    let mut f = updater(&server, "0.1.0", UpdateChannel::Stable);
    let file = f._dir.path().join("My DeezRust.AppImage");
    std::fs::write(&file, "the old image").unwrap();
    f.updater = f
        .updater
        .with_installation(Installation::AppImage(file.clone()));
    f.updater
        .run_cycle(&Updates::default())
        .await
        .unwrap()
        .unwrap();
    // Not before the user quits.
    assert_eq!(std::fs::read(&file).unwrap(), b"the old image");
    assert!(f.updater.run_exit_hook().unwrap());
    assert_eq!(std::fs::read(&file).unwrap(), b"the new image");
    assert!(!f.updater.run_exit_hook().unwrap());
}

#[cfg(target_arch = "x86_64")]
#[tokio::test]
async fn an_installation_updated_by_hand_downloads_nothing() {
    let server = linux_github(b"the new image");
    for by_hand in [
        Installation::Package,
        Installation::ReadOnlyAppImage("/opt/DeezRust.AppImage".into()),
    ] {
        let mut f = updater(&server, "0.1.0", UpdateChannel::Stable);
        f.updater = f.updater.with_installation(by_hand);
        let cycle = f.updater.run_cycle(&Updates::default()).await;
        let info = cycle.unwrap().unwrap();
        assert_eq!(f.updater.status(), UpdateStatus::Available(info.clone()));
        let refused = f.updater.download(&info, |_| {}).await;
        assert!(matches!(refused, Err(UpdateError::ByHand)));
        // Still on offer.
        assert_eq!(f.updater.status(), UpdateStatus::Available(info));
    }
    assert_eq!(server.count("/dl/"), 0);
}
