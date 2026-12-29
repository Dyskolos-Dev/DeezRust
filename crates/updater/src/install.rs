//! How this copy of DeezRust gets a new version: what the system it runs on, and the way it was
//! installed, allow.
use crate::error::{Result, UpdateError};
use crate::release::GithubAsset;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installation {
    /// Windows: the installer of the new version runs silently.
    Setup,
    /// Linux: this AppImage file, which the new one replaces.
    AppImage(PathBuf),
    /// Linux: this AppImage file, where DeezRust cannot write. New versions are only announced.
    ReadOnlyAppImage(PathBuf),
    /// Linux: a package or an archive. New versions are only announced.
    Package,
}

impl Installation {
    /// That of the running program.
    pub fn detect() -> Self {
        if cfg!(windows) {
            return Self::Setup;
        }
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        let exe = std::env::current_exe().unwrap_or_default();
        match running_appimage(&exe, var("APPIMAGE"), var("APPDIR")) {
            Some(file) if can_replace(&file) => Self::AppImage(file),
            Some(file) => Self::ReadOnlyAppImage(file),
            None => Self::Package,
        }
    }

    /// Whether DeezRust can install a new version; otherwise the user does.
    pub fn updates_itself(&self) -> bool {
        matches!(self, Self::Setup | Self::AppImage(_))
    }

    /// What a release has for this copy: the file to install, or, when the user does it, any of
    /// those for this system.
    pub(crate) fn asset<'a>(&self, assets: &'a [GithubAsset]) -> Option<&'a GithubAsset> {
        let find =
            |fits: fn(&str) -> bool| assets.iter().find(|a| fits(&a.name.to_ascii_lowercase()));
        match self {
            Self::Setup => find(is_setup),
            Self::AppImage(_) => find(is_appimage),
            Self::ReadOnlyAppImage(_) | Self::Package => {
                find(|name| is_appimage(name) || is_deb(name) || is_archive(name))
            }
        }
    }
}

/// `DeezRust-Setup-<version>-x64.exe`.
fn is_setup(name: &str) -> bool {
    name.starts_with("deezrust-setup-") && name.ends_with(".exe")
}

// The Linux files are for x86_64 only: elsewhere, there is nothing to offer.

/// `DeezRust-<version>-x86_64.AppImage`.
fn is_appimage(name: &str) -> bool {
    cfg!(target_arch = "x86_64")
        && name.starts_with("deezrust-")
        && name.ends_with("-x86_64.appimage")
}

/// `deezrust_<version>_amd64.deb`.
fn is_deb(name: &str) -> bool {
    cfg!(target_arch = "x86_64") && name.starts_with("deezrust_") && name.ends_with("_amd64.deb")
}

/// `DeezRust-<version>-linux-x86_64.tar.gz`.
fn is_archive(name: &str) -> bool {
    cfg!(target_arch = "x86_64")
        && name.starts_with("deezrust-")
        && name.ends_with("-linux-x86_64.tar.gz")
}

/// The AppImage `exe` runs from. Programs started by another AppImage inherit the variables of
/// that one, hence the check on `appdir`, where the image is mounted.
fn running_appimage(
    exe: &Path,
    appimage: Option<PathBuf>,
    appdir: Option<PathBuf>,
) -> Option<PathBuf> {
    let mount = appdir?;
    let mount = mount.canonicalize().unwrap_or(mount);
    let file = appimage.filter(|file| file.is_absolute() && exe.starts_with(mount))?;
    // The file itself, not a link to it.
    Some(file.canonicalize().unwrap_or(file))
}

/// Whether a new file can take the place of `file`: that is up to its folder.
#[cfg(unix)]
fn can_replace(file: &Path) -> bool {
    use rustix::fs::{access, Access};
    let folder = file.parent().filter(|_| file.is_file());
    folder.is_some_and(|folder| access(folder, Access::WRITE_OK | Access::EXEC_OK).is_ok())
}

#[cfg(not(unix))]
fn can_replace(_file: &Path) -> bool {
    false
}

/// Puts a copy of `new`, whose SHA-256 is `digest`, in the place of `file`, with the permissions
/// of `file`. At any moment, and whatever fails, `file` is either the old one or the new one,
/// complete. A program running from the old one goes on.
pub(crate) fn replace(file: &Path, new: &Path, digest: &str) -> Result<()> {
    // Only a rename within a folder is atomic.
    let mut name = std::ffi::OsString::from(".");
    name.push(file.file_name().unwrap_or_default());
    name.push(".new");
    let staged = file.with_file_name(name);
    let done = stage(&staged, file, new, digest)
        .and_then(|()| std::fs::rename(&staged, file).map_err(UpdateError::Replace));
    if done.is_err() {
        let _ = std::fs::remove_file(&staged);
        return done;
    }
    #[cfg(unix)]
    if let Some(Ok(folder)) = file.parent().map(std::fs::File::open) {
        let _ = folder.sync_all();
    }
    Ok(())
}

fn stage(staged: &Path, file: &Path, new: &Path, digest: &str) -> Result<()> {
    let copy = || -> std::io::Result<()> {
        let permissions = std::fs::metadata(file)?.permissions();
        // What an interrupted update left.
        match std::fs::remove_file(staged) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut from = std::fs::File::open(new)?;
        let mut to = std::fs::File::create_new(staged)?;
        std::io::copy(&mut from, &mut to)?;
        to.set_permissions(permissions)?;
        to.sync_all()
    };
    copy().map_err(UpdateError::Replace)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    crate::checksum::check_digest(&name, digest, &crate::checksum::sha256_file(staged)?)
}

/// Starts `file` once this process has ended, however long that takes.
#[cfg(unix)]
pub(crate) fn start_after_us(file: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    // Its input ends when we do.
    const WAIT: &str = r#"read -r _; exec "$0" </dev/null"#;
    keep_descriptors();
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", WAIT])
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        // These were for our own window.
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("DESKTOP_STARTUP_ID")
        // Not closed with the terminal we may have been started from.
        .process_group(0);
    if unpacked(std::env::var_os("APPDIR").map(PathBuf::from)) {
        command.env("APPIMAGE_EXTRACT_AND_RUN", "1");
    }
    let mut child = command.spawn().map_err(UpdateError::Relaunch)?;
    // Open until we end; not inherited by the programs we start.
    std::mem::forget(child.stdin.take());
    Ok(())
}

/// Has the programs we start inherit no more than their input and outputs. The AppImage runtime
/// leaves us descriptors that hold the image mounted, even once we have ended.
#[cfg(unix)]
fn keep_descriptors() {
    use rustix::io::{fcntl_setfd, FdFlags};
    let Ok(open) = std::fs::read_dir("/proc/self/fd") else {
        return;
    };
    for fd in open.flatten() {
        let fd = fd.file_name().to_str().and_then(|n| n.parse().ok());
        if let Some(fd) = fd.filter(|fd| *fd > 2) {
            // SAFETY: borrowed for this call only, which fails if it was closed meanwhile and
            // otherwise changes nothing for this process.
            let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
            let _ = fcntl_setfd(fd, FdFlags::CLOEXEC);
        }
    }
}

#[cfg(not(unix))]
pub(crate) fn start_after_us(_file: &Path) -> Result<()> {
    Err(UpdateError::Relaunch(
        std::io::ErrorKind::Unsupported.into(),
    ))
}

/// Whether the AppImage was unpacked rather than mounted (`--appimage-extract-and-run`): the next
/// one must be too.
#[cfg(unix)]
fn unpacked(appdir: Option<PathBuf>) -> bool {
    let name = appdir.as_deref().and_then(Path::file_name);
    name.is_some_and(|n| n.to_string_lossy().starts_with("appimage_extracted"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_appimage_is_known_by_where_it_runs_from() {
        let image = || Some(PathBuf::from("/home/me/DeezRust.AppImage"));
        let mount = || Some(PathBuf::from("/tmp/.mount_DeezRu1"));
        let inside = Path::new("/tmp/.mount_DeezRu1/usr/bin/deezrust");
        let installed = Path::new("/usr/bin/deezrust");
        if cfg!(unix) {
            assert_eq!(running_appimage(inside, image(), mount()), image());
        }
        assert_eq!(running_appimage(inside, None, mount()), None);
        assert_eq!(running_appimage(installed, None, None), None);
        // Started from a terminal that is itself an AppImage.
        assert_eq!(running_appimage(installed, image(), mount()), None);
    }

    #[test]
    fn the_file_is_replaced_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("DeezRust.AppImage");
        let new = dir.path().join("download");
        let files = || std::fs::read_dir(dir.path()).unwrap().count();
        std::fs::write(&file, "old").unwrap();
        std::fs::write(&new, "abc").unwrap();
        // An update that was cut short.
        std::fs::write(dir.path().join(".DeezRust.AppImage.new"), "a").unwrap();
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

        let wrong = replace(&file, &new, &ABC.replace('b', "c"));
        assert!(matches!(wrong, Err(UpdateError::ChecksumMismatch { .. })));
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        assert_eq!(files(), 2);
        let missing = replace(&file, &dir.path().join("none"), ABC);
        assert!(matches!(missing, Err(UpdateError::Replace(_))));
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        assert_eq!(files(), 2);

        replace(&file, &new, ABC).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        assert_eq!(files(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn the_new_file_has_the_permissions_of_the_old_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("DeezRust.AppImage");
        let new = dir.path().join("download");
        std::fs::write(&new, "").unwrap();
        const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        for mode in [0o755, 0o700, 0o775] {
            std::fs::write(&file, "old").unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(mode)).unwrap();
            assert!(can_replace(&file));
            replace(&file, &new, EMPTY).unwrap();
            let found = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(found & 0o7777, mode);
        }
        // Gone: nothing to replace.
        std::fs::remove_file(&file).unwrap();
        assert!(!can_replace(&file));
    }

    #[cfg(unix)]
    #[test]
    fn the_next_one_is_unpacked_when_this_one_was() {
        let is = |dir: &str| unpacked(Some(dir.into()));
        assert!(is("/tmp/appimage_extracted_0123abcd"));
        assert!(!is("/tmp/.mount_DeezRu1"));
        assert!(!unpacked(None));
    }
}
