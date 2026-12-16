//! "Skip this version": the skipped version is kept in a small text file.
use crate::release::parse_version;
use semver::Version;
use std::io;
use std::path::{Path, PathBuf};

pub const SKIP_FILE: &str = "skipped_version.txt";

pub fn skip_file(config_dir: &Path) -> PathBuf {
    config_dir.join(SKIP_FILE)
}

/// The skipped version, if any; a missing or unreadable file means none.
pub fn read(config_dir: &Path) -> Option<Version> {
    let text = std::fs::read_to_string(skip_file(config_dir)).ok()?;
    parse_version(text.trim()).ok()
}

pub fn write(config_dir: &Path, version: &Version) -> io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let path = skip_file(config_dir);
    let tmp = path.with_extension("txt.tmp");
    std::fs::write(&tmp, version.to_string())?;
    std::fs::rename(tmp, path)
}

pub fn clear(config_dir: &Path) -> io::Result<()> {
    match std::fs::remove_file(skip_file(config_dir)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("nested");
        assert_eq!(read(&cfg), None);
        let v = Version::parse("1.2.3-beta.1").unwrap();
        write(&cfg, &v).unwrap();
        assert_eq!(read(&cfg), Some(v));
        clear(&cfg).unwrap();
        assert_eq!(read(&cfg), None);
        clear(&cfg).unwrap();
    }

    #[test]
    fn garbage_means_none() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(skip_file(dir.path()), "not a version").unwrap();
        assert_eq!(read(dir.path()), None);
    }
}
