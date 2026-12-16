//! `SHA256SUMS` parsing and file hashing.
use crate::error::{Result, UpdateError};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

/// Lower-case hex of a digest.
pub fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Parse `sha256sum` output: `<64 hex>  <name>` or `<64 hex> *<name>` (binary marker).
/// Blank lines, `#` comments, a UTF-8 BOM and CRLF line ends are tolerated; malformed lines
/// are ignored. Returns file name → lower-case hex digest.
pub fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((hash, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let name = rest.trim_start().trim_start_matches('*').trim();
        if !name.is_empty() {
            map.insert(name.to_string(), hash.to_ascii_lowercase());
        }
    }
    map
}

/// SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(to_hex(&hasher.finalize()))
}

/// Compare a computed digest against the expected one (case-insensitive).
pub fn check_digest(file: &str, expected: &str, actual: &str) -> Result<()> {
    if expected.eq_ignore_ascii_case(actual) {
        Ok(())
    } else {
        Err(UpdateError::ChecksumMismatch {
            file: file.to_string(),
            expected: expected.to_ascii_lowercase(),
            actual: actual.to_ascii_lowercase(),
        })
    }
}

/// Hash `path` and verify it against the `name` entry of a `SHA256SUMS` document.
pub fn verify_file(path: &Path, name: &str, sums: &str) -> Result<()> {
    let expected = parse_sha256sums(sums)
        .remove(name)
        .ok_or_else(|| UpdateError::ChecksumEntryMissing(name.to_string()))?;
    check_digest(name, &expected, &sha256_file(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    // sha256("abc")
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn parses_both_marker_styles_and_crlf() {
        let text = format!(
            "\u{feff}# comment\r\n{ABC}  DeezRust-Setup-1.0.0-x64.exe\r\n\r\n{} *portable.zip\r\nnot a hash line\r\n",
            ABC.to_ascii_uppercase()
        );
        let m = parse_sha256sums(&text);
        assert_eq!(m.len(), 2);
        assert_eq!(m["DeezRust-Setup-1.0.0-x64.exe"], ABC);
        assert_eq!(m["portable.zip"], ABC);
    }

    #[test]
    fn rejects_short_hashes() {
        assert!(parse_sha256sums("abcd  file.exe\n").is_empty());
    }

    #[test]
    fn verifies_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.exe");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), ABC);
        let sums = format!("{ABC}  a.exe\n");
        verify_file(&p, "a.exe", &sums).unwrap();
    }

    #[test]
    fn detects_tampering_and_missing_entry() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.exe");
        std::fs::write(&p, b"abd").unwrap();
        let sums = format!("{ABC}  a.exe\n");
        assert!(matches!(
            verify_file(&p, "a.exe", &sums),
            Err(UpdateError::ChecksumMismatch { .. })
        ));
        assert!(matches!(
            verify_file(&p, "b.exe", &sums),
            Err(UpdateError::ChecksumEntryMissing(_))
        ));
    }
}
