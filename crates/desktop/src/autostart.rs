//! Start with Windows: a value in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//! (per user, no admin rights) that launches this executable with [`MINIMIZED_ARG`], so the
//! app comes up in the tray. On Linux, `deezrust.desktop` in `~/.config/autostart` does the same
//! for the session. On other platforms this does nothing.

use std::path::Path;

/// Argument passed to the app when Windows starts it.
pub const MINIMIZED_ARG: &str = "--minimized";

/// Name of the value in the Run key.
pub const RUN_VALUE_NAME: &str = "DeezRust";

#[derive(Debug, thiserror::Error)]
pub enum AutostartError {
    #[error("cannot find the current executable: {0}")]
    Exe(#[source] std::io::Error),
    #[error("registry error: {0}")]
    Registry(#[source] std::io::Error),
    #[error("cannot write the autostart entry: {0}")]
    Entry(#[source] std::io::Error),
}

/// The command stored in the registry: the quoted executable path, then `--minimized`.
pub fn command_line(exe: &Path) -> String {
    format!("\"{}\" {MINIMIZED_ARG}", exe.display())
}

/// Whether the process arguments (without argv[0]) ask for a minimized start.
pub fn started_minimized<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|a| a.as_ref() == MINIMIZED_ARG)
}

/// Turn "start with Windows" on or off. On turns it on for the *current* executable path
/// (call it again after the app moved, e.g. after an update).
pub fn set_enabled(enabled: bool) -> Result<(), AutostartError> {
    imp::set_enabled(enabled)
}

/// Whether the entry exists.
pub fn is_enabled() -> bool {
    imp::is_enabled()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    use winreg::RegKey;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    pub fn set_enabled(enabled: bool) -> Result<(), AutostartError> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let run = hkcu
            .open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE)
            .map_err(AutostartError::Registry)?;
        if enabled {
            let exe = std::env::current_exe().map_err(AutostartError::Exe)?;
            run.set_value(RUN_VALUE_NAME, &command_line(&exe))
                .map_err(AutostartError::Registry)
        } else {
            match run.delete_value(RUN_VALUE_NAME) {
                Ok(()) => Ok(()),
                // Already off.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(AutostartError::Registry(e)),
            }
        }
    }

    pub fn is_enabled() -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN_KEY, KEY_READ)
            .and_then(|run| run.get_value::<String, _>(RUN_VALUE_NAME))
            .is_ok()
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as imp;

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::AutostartError;

    pub fn set_enabled(_enabled: bool) -> Result<(), AutostartError> {
        Ok(())
    }

    pub fn is_enabled() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_quoted_and_minimized() {
        let cmd = command_line(Path::new(r"C:\Program Files\DeezRust\deezrust.exe"));
        assert_eq!(
            cmd,
            r#""C:\Program Files\DeezRust\deezrust.exe" --minimized"#
        );
    }

    #[test]
    fn detects_the_minimized_flag() {
        assert!(started_minimized(["--foo", "--minimized"]));
        assert!(!started_minimized(["--foo"]));
        assert!(!started_minimized(Vec::<String>::new()));
    }
}
