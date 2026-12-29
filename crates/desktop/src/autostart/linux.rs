//! The XDG autostart entry (<https://specifications.freedesktop.org/autostart-spec/latest/>).

use super::{AutostartError, MINIMIZED_ARG};
use crate::DESKTOP_ID;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

pub fn set_enabled(enabled: bool) -> Result<(), AutostartError> {
    let file = entry_file().ok_or_else(|| {
        AutostartError::Entry(Error::new(ErrorKind::NotFound, "no home directory"))
    })?;
    if enabled {
        write(&file, &program()?)
    } else {
        match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            // Already off.
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AutostartError::Entry(e)),
        }
    }
}

pub fn is_enabled() -> bool {
    entry_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .is_some_and(|entry| is_on(&entry))
}

/// The desktop's own settings turn an entry off with one of these rather than remove it.
fn is_on(entry: &str) -> bool {
    !entry.lines().any(|line| {
        let line: String = line.split_whitespace().collect();
        line == "Hidden=true" || line == "X-GNOME-Autostart-enabled=false"
    })
}

fn entry_file() -> Option<PathBuf> {
    // The spec has relative paths ignored.
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".config")))?;
    Some(
        config
            .join("autostart")
            .join(format!("{DESKTOP_ID}.desktop")),
    )
}

/// What to start at login.
fn program() -> Result<PathBuf, AutostartError> {
    let exe = std::env::current_exe().map_err(AutostartError::Exe)?;
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    Ok(appimage(&exe, var("APPIMAGE"), var("APPDIR")).unwrap_or(exe))
}

/// The AppImage `exe` runs from: its own path is in a mount that goes away with it. Programs
/// started by another AppImage inherit the variables of that one, hence the check on `appdir`.
fn appimage(exe: &Path, appimage: Option<PathBuf>, appdir: Option<PathBuf>) -> Option<PathBuf> {
    let mount = appdir?;
    let mount = mount.canonicalize().unwrap_or(mount);
    appimage.filter(|file| file.is_absolute() && exe.starts_with(mount))
}

fn write(file: &Path, program: &Path) -> Result<(), AutostartError> {
    let program = program.to_str().ok_or_else(|| {
        let reason = "the path of DeezRust is not valid UTF-8";
        AutostartError::Entry(Error::new(ErrorKind::InvalidInput, reason))
    })?;
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=DeezRust\n\
         Icon={DESKTOP_ID}\n\
         Exec={} {MINIMIZED_ARG}\n\
         Terminal=false\n",
        quote(program)
    );
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(AutostartError::Entry)?;
    }
    std::fs::write(file, entry).map_err(AutostartError::Entry)
}

/// `arg` as one quoted argument of an `Exec` key. Two escapings pile up: that of the quotes, then
/// that of any string in a desktop entry, where a backslash is written twice. `%` starts a field
/// code, even in quotes.
fn quote(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_is_quoted_as_the_spec_wants() {
        assert_eq!(
            quote("/opt/Deez Rust/deezrust"),
            r#""/opt/Deez Rust/deezrust""#
        );
        assert_eq!(quote("/a$b`c"), r#""/a\\$b\\`c""#);
        assert_eq!(quote(r#"/a"b\c"#), r#""/a\\"b\\\\c""#);
        assert_eq!(quote("/100%/é"), r#""/100%%/é""#);
    }

    #[test]
    fn an_appimage_is_started_by_its_file() {
        let image = || Some(PathBuf::from("/home/me/DeezRust.AppImage"));
        let mount = || Some(PathBuf::from("/tmp/.mount_DeezRu1"));
        let inside = Path::new("/tmp/.mount_DeezRu1/usr/bin/deezrust");
        let installed = Path::new("/usr/bin/deezrust");
        assert_eq!(appimage(inside, image(), mount()), image());
        assert_eq!(appimage(installed, None, None), None);
        // Started from a terminal that is itself an AppImage.
        assert_eq!(appimage(installed, image(), mount()), None);
    }

    #[test]
    fn entries_turned_off_by_the_desktop_are_off() {
        assert!(is_on("[Desktop Entry]\nExec=deezrust\n"));
        assert!(!is_on("[Desktop Entry]\nHidden=true\n"));
        assert!(!is_on(
            "[Desktop Entry]\nX-GNOME-Autostart-enabled = false\n"
        ));
    }
}
