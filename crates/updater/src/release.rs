//! GitHub release payloads and the per-channel selection of the newest one.
use crate::error::{Result, UpdateError};
use crate::install::Installation;
use dz_core::settings::UpdateChannel;
use semver::Version;
use serde::{Deserialize, Serialize};

/// Name of the checksum asset attached to every release.
pub const CHECKSUMS_ASSET: &str = "SHA256SUMS";

/// Subset of the GitHub REST `releases` payload that the updater reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GithubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GithubAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

/// A downloadable file of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

impl From<&GithubAsset> for Asset {
    fn from(a: &GithubAsset) -> Self {
        Self {
            name: a.name.clone(),
            url: a.browser_download_url.clone(),
            size: a.size,
        }
    }
}

/// An update offered to the user.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateInfo {
    pub version: Version,
    pub tag: String,
    /// Release notes (Markdown); empty when the release has no body.
    pub notes: String,
    /// RFC 3339 timestamp as given by GitHub.
    pub published_at: Option<String>,
    pub prerelease: bool,
    /// What installs it: the Windows installer or the AppImage. When the user does that, one of
    /// the files they can choose from.
    pub installer: Asset,
    /// `SHA256SUMS`, required to download.
    pub checksums: Option<Asset>,
}

/// Parse a release tag such as `v1.2.3`, `V1.2.3` or `1.2.3-beta.1`.
pub fn parse_version(tag: &str) -> Result<Version> {
    let trimmed = tag.trim();
    let raw = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    Version::parse(raw).map_err(|_| UpdateError::Version(tag.to_string()))
}

/// Pick the newest release strictly newer than `current` for `channel`.
///
/// Skipped: drafts, tags that are not semver, releases without a file for `installation`, and, on
/// [`UpdateChannel::Stable`], GitHub pre-releases and versions carrying a semver pre-release tag.
pub fn select_release(
    releases: &[GithubRelease],
    current: &Version,
    channel: UpdateChannel,
    installation: &Installation,
) -> Option<UpdateInfo> {
    releases
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let version = parse_version(&r.tag_name).ok()?;
            let prerelease = r.prerelease || !version.pre.is_empty();
            if prerelease && channel == UpdateChannel::Stable {
                return None;
            }
            if version <= *current {
                return None;
            }
            let installer = installation.asset(&r.assets)?;
            Some(UpdateInfo {
                version,
                tag: r.tag_name.clone(),
                notes: r.body.clone().unwrap_or_default(),
                published_at: r.published_at.clone(),
                prerelease,
                installer: installer.into(),
                checksums: r
                    .assets
                    .iter()
                    .find(|a| a.name == CHECKSUMS_ASSET)
                    .map(Asset::from),
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped like the GitHub API response (extra fields included on purpose).
    const FIXTURE: &str = r###"[
      {"tag_name":"v0.4.0","name":"0.4.0 draft","draft":true,"prerelease":false,
       "published_at":null,"body":"draft","assets":[
         {"name":"DeezRust-Setup-0.4.0-x64.exe","browser_download_url":"https://x/d.exe","size":1}]},
      {"tag_name":"v0.3.0-beta.1","name":"beta","draft":false,"prerelease":true,
       "published_at":"2026-03-01T10:00:00Z","body":"## Beta notes","html_url":"https://x","assets":[
         {"name":"DeezRust-Setup-0.3.0-beta.1-x64.exe","browser_download_url":"https://x/b.exe","size":30,"content_type":"a"},
         {"name":"SHA256SUMS","browser_download_url":"https://x/bsums","size":200}]},
      {"tag_name":"v0.2.0","name":"0.2.0","draft":false,"prerelease":false,
       "published_at":"2026-02-01T10:00:00Z","body":"## Stable notes","assets":[
         {"name":"DeezRust-Setup-0.2.0-x64.exe","browser_download_url":"https://x/s.exe","size":20},
         {"name":"DeezRust-0.2.0-x64-portable.zip","browser_download_url":"https://x/s.zip","size":21},
         {"name":"SHA256SUMS","browser_download_url":"https://x/ssums","size":100}]},
      {"tag_name":"v0.2.5","name":"no assets","draft":false,"prerelease":false,
       "published_at":"2026-02-15T10:00:00Z","body":null,"assets":[]},
      {"tag_name":"nightly","draft":false,"prerelease":false,"assets":[]},
      {"tag_name":"v0.1.0","draft":false,"prerelease":false,"published_at":"2026-01-01T10:00:00Z",
       "assets":[{"name":"DeezRust-Setup-0.1.0-x64.exe","browser_download_url":"https://x/o.exe","size":10}]}
    ]"###;

    fn releases() -> Vec<GithubRelease> {
        serde_json::from_str(FIXTURE).unwrap()
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn select(rs: &[GithubRelease], current: &Version, ch: UpdateChannel) -> Option<UpdateInfo> {
        select_release(rs, current, ch, &Installation::Setup)
    }

    #[test]
    fn parses_tags_with_and_without_v() {
        assert_eq!(parse_version("v1.2.3").unwrap(), v("1.2.3"));
        assert_eq!(parse_version("V1.2.3").unwrap(), v("1.2.3"));
        assert_eq!(parse_version("1.2.3").unwrap(), v("1.2.3"));
        assert_eq!(parse_version(" v1.2.3-rc.1 ").unwrap(), v("1.2.3-rc.1"));
        assert!(parse_version("nightly").is_err());
        assert!(parse_version("v1.2").is_err());
        assert!(parse_version("vv1.2.3").is_err());
    }

    #[test]
    fn stable_skips_prereleases_drafts_and_releases_without_installer() {
        let info = select(&releases(), &v("0.1.0"), UpdateChannel::Stable).unwrap();
        assert_eq!(info.version, v("0.2.0"));
        assert_eq!(info.notes, "## Stable notes");
        assert_eq!(info.published_at.as_deref(), Some("2026-02-01T10:00:00Z"));
        assert_eq!(info.installer.name, "DeezRust-Setup-0.2.0-x64.exe");
        assert_eq!(info.installer.url, "https://x/s.exe");
        assert_eq!(info.checksums.unwrap().url, "https://x/ssums");
        assert!(!info.prerelease);
    }

    #[test]
    fn beta_includes_prereleases_but_not_drafts() {
        let info = select(&releases(), &v("0.1.0"), UpdateChannel::Beta).unwrap();
        assert_eq!(info.version, v("0.3.0-beta.1"));
        assert!(info.prerelease);
        assert_eq!(info.notes, "## Beta notes");
    }

    #[test]
    fn nothing_offered_when_current_is_newest() {
        assert!(select(&releases(), &v("0.2.0"), UpdateChannel::Stable).is_none());
        assert!(select(&releases(), &v("0.3.0-beta.1"), UpdateChannel::Beta).is_none());
        assert!(select(&releases(), &v("9.0.0"), UpdateChannel::Beta).is_none());
    }

    #[test]
    fn final_release_beats_its_own_beta() {
        let mut rs = releases();
        rs.push(GithubRelease {
            tag_name: "v0.3.0".into(),
            name: None,
            body: None,
            draft: false,
            prerelease: false,
            published_at: None,
            assets: vec![GithubAsset {
                name: "DeezRust-Setup-0.3.0-x64.exe".into(),
                browser_download_url: "https://x/f.exe".into(),
                size: 1,
            }],
        });
        let info = select(&rs, &v("0.3.0-beta.1"), UpdateChannel::Stable).unwrap();
        assert_eq!(info.version, v("0.3.0"));
        assert_eq!(info.notes, "");
        assert!(info.checksums.is_none());
    }

    #[test]
    fn semver_prerelease_tag_without_github_flag_is_not_stable() {
        let rs: Vec<GithubRelease> = serde_json::from_str(
            r#"[{"tag_name":"v1.0.0-rc.1","prerelease":false,"assets":[
              {"name":"DeezRust-Setup-1.0.0-rc.1-x64.exe","browser_download_url":"https://x/r.exe"}]}]"#,
        )
        .unwrap();
        assert!(select(&rs, &v("0.1.0"), UpdateChannel::Stable).is_none());
        assert!(select(&rs, &v("0.1.0"), UpdateChannel::Beta).is_some());
    }

    #[test]
    fn empty_list() {
        assert!(select(&[], &v("0.1.0"), UpdateChannel::Beta).is_none());
    }

    /// A release with these files.
    fn release(version: &str, names: &[&str]) -> GithubRelease {
        let asset = |name: &&str| GithubAsset {
            name: (*name).into(),
            browser_download_url: format!("https://x/{name}"),
            size: 1,
        };
        GithubRelease {
            tag_name: format!("v{version}"),
            name: None,
            body: None,
            draft: false,
            prerelease: false,
            published_at: None,
            assets: names.iter().map(asset).collect(),
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn each_installation_is_offered_what_it_can_use() {
        let all = [
            "DeezRust-1.2.0-linux-x86_64.tar.gz",
            "DeezRust-1.2.0-x64-portable.zip",
            "DeezRust-1.2.0-x86_64.AppImage",
            "DeezRust-Setup-1.2.0-x64.exe",
            "SHA256SUMS",
            "deezrust_1.2.0_amd64.deb",
        ];
        // The next one came out for Windows only, the one after for Linux only.
        let rs = [
            release("1.2.0", &all),
            release("1.3.0", &["DeezRust-Setup-1.3.0-x64.exe", "SHA256SUMS"]),
            release("1.4.0", &["deezrust_1.4.0_amd64.deb", "SHA256SUMS"]),
        ];
        let image = || "/home/me/DeezRust.AppImage".into();
        let offered = |rs: &[GithubRelease], installation| {
            let info = select_release(rs, &v("1.1.1"), UpdateChannel::Stable, &installation);
            info.map(|i| (i.version.to_string(), i.installer.name))
        };
        let (setup, appimage) = (all[3].to_owned(), all[2].to_owned());
        assert_eq!(
            offered(&rs[..1], Installation::Setup),
            Some(("1.2.0".into(), setup))
        );
        assert_eq!(offered(&rs, Installation::Setup).unwrap().0, "1.3.0");
        assert_eq!(
            offered(&rs, Installation::AppImage(image())),
            Some(("1.2.0".into(), appimage))
        );
        for by_hand in [
            Installation::ReadOnlyAppImage(image()),
            Installation::Package,
        ] {
            assert_eq!(offered(&rs[..2], by_hand.clone()).unwrap().0, "1.2.0");
            assert_eq!(offered(&rs, by_hand.clone()).unwrap().0, "1.4.0");
            assert_eq!(offered(&rs[1..2], by_hand), None);
        }
    }
}
