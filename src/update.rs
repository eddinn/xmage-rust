//! Whether a newer version is out: at start the client asks GitHub for the project's releases
//! and, when one is newer than this build, the header links to it. Nothing downloads or
//! installs by itself. Turned off under Preferences → Game, the client asks nothing.
use std::time::Duration;

use anyhow::Result;
use serde::Deserialize;

/// The setting that turns the check on or off; on unless turned off.
pub const SETTING: &str = "update-check";
/// Where the project's releases are listed, newest first.
const RELEASES: &str = "https://api.github.com/repos/eddinn/xmage-rust/releases?per_page=20";
/// Release pages must be under here to be linked.
const PAGES: &str = "https://github.com/eddinn/xmage-rust/releases/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The version as tagged, without the leading v: "0.2.0", "0.1.0-beta".
    pub version: String,
    /// The release's page on GitHub.
    pub page: String,
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// The newest release newer than this build, if there is one.
pub fn check() -> Result<Option<Release>> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .user_agent(concat!("xmage-rust/", env!("CARGO_PKG_VERSION")))
            .timeout_global(Some(Duration::from_secs(15)))
            .https_only(true)
            .build(),
    );
    let text = agent
        .get(RELEASES)
        .header("Accept", "application/vnd.github+json")
        .call()?
        .into_body()
        .with_config()
        .limit(1 << 20)
        .read_to_string()?;
    let listed: Vec<Listed> = serde_json::from_str(&text)?;
    Ok(newest(&listed, env!("CARGO_PKG_VERSION")))
}

fn newest(listed: &[Listed], current: &str) -> Option<Release> {
    // A build of a pre-release hears of later pre-releases too; a release build only of
    // releases, as GitHub marks them.
    let testing = current.contains('-');
    listed
        .iter()
        .filter(|release| !release.draft && release.html_url.starts_with(PAGES))
        .filter(|release| testing || !(release.prerelease || release.tag_name.contains('-')))
        .filter_map(|release| {
            let version = release.tag_name.trim_start_matches('v');
            let parsed = parse(version)?;
            Some((parsed, version, &release.html_url))
        })
        .filter(|(parsed, _, _)| parse(current).is_some_and(|current| *parsed > current))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, version, page)| Release {
            version: version.to_owned(),
            page: page.clone(),
        })
}

/// A version as (major, minor, patch, released), where a pre-release such as 0.1.0-beta comes
/// before 0.1.0 itself. Pre-releases of one version count as one.
fn parse(version: &str) -> Option<(u64, u64, u64, bool)> {
    let (numbers, pre) = match version.split_once('-') {
        Some((numbers, _)) => (numbers, true),
        None => (version, false),
    };
    let mut parts = numbers.split('.').map(|part| part.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??, !pre);
    parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(tag: &str) -> Listed {
        Listed {
            tag_name: tag.to_owned(),
            html_url: format!("{PAGES}tag/{tag}"),
            draft: false,
            prerelease: tag.contains('-'),
        }
    }

    #[test]
    fn only_a_newer_release_is_named() {
        let releases = [listed("v0.1.0-beta"), listed("v0.2.0"), listed("v0.1.1")];
        assert_eq!(newest(&releases, "0.1.0").unwrap().version, "0.2.0");
        assert_eq!(newest(&releases, "0.2.0"), None);
        assert_eq!(
            newest(&[listed("v0.1.0")], "0.1.0-beta").unwrap().version,
            "0.1.0",
            "the release after its beta"
        );
        assert_eq!(newest(&[listed("v0.1.0-beta")], "0.1.0"), None);
        assert_eq!(
            newest(&[listed("v0.2.0-beta")], "0.1.0"),
            None,
            "a release build skips pre-releases"
        );
        assert_eq!(
            newest(&[listed("v0.2.0-beta")], "0.1.0-beta")
                .unwrap()
                .version,
            "0.2.0-beta"
        );
        let mut elsewhere = listed("v9.0.0");
        elsewhere.html_url = "https://example.com/v9".to_owned();
        let mut draft = listed("v8.0.0");
        draft.draft = true;
        assert_eq!(
            newest(&[elsewhere, draft, listed("nightly")], "0.1.0"),
            None
        );
    }
}
