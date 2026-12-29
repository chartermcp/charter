//! Looks up GitHub Releases for `charter version`.

use laravel::http::client;
use laravel::prelude::*;
use semver::Version;
use serde::Deserialize;

const RELEASES_URL: &str = "https://api.github.com/repos/chartermcp/charter/releases";
const LATEST_STABLE_URL: &str = "https://api.github.com/repos/chartermcp/charter/releases/latest";

/// Result of comparing this binary with the newest matching GitHub Release.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VersionReport {
    /// Version of the running binary.
    pub(crate) version: String,
    /// Newest published version that matches this binary, when the lookup succeeded.
    pub(crate) latest: Option<String>,
    /// Whether `latest` is newer than `version`.
    pub(crate) update_available: Option<bool>,
    /// GitHub page for `latest`.
    pub(crate) url: Option<String>,
    /// Why the GitHub lookup failed, when it did.
    pub(crate) error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
}

/// Compare `current` with the newest matching GitHub Release.
///
/// A prerelease such as `1.0.0-rc.1` follows the newest published release,
/// including other prereleases. A stable version follows GitHub's latest stable
/// release. If the lookup or parse fails, the report still carries `current`
/// so the command can print it.
pub(crate) async fn check(current: &str) -> VersionReport {
    match fetch_latest(current).await {
        Ok(release) => compare(current, release),
        Err(error) => VersionReport {
            version: current.to_owned(),
            latest: None,
            update_available: None,
            url: None,
            error: Some(error),
        },
    }
}

async fn fetch_latest(current: &str) -> Result<GithubRelease, String> {
    let request = github_request(releases_url(current));
    let response = request
        .await
        .map_err(|error| format!("could not reach GitHub Releases: {error}"))?;

    if !response.successful() {
        return Err(format!("GitHub Releases returned {}", response.status()));
    }

    if is_prerelease_channel(current) {
        let releases: Vec<GithubRelease> = response
            .json()
            .map_err(|error| format!("GitHub Releases returned an unreadable body: {error}"))?;
        releases
            .into_iter()
            .find(|release| !release.draft)
            .ok_or_else(|| String::from("GitHub Releases listed no published release"))
    } else {
        let release: GithubRelease = response
            .json()
            .map_err(|error| format!("GitHub Releases returned an unreadable body: {error}"))?;
        if release.draft {
            Err(String::from("GitHub Releases listed no published release"))
        } else {
            Ok(release)
        }
    }
}

fn github_request(url: &str) -> client::PendingRequest {
    client::get(url)
        .timeout(3.seconds())
        .accept("application/vnd.github+json")
        .header("User-Agent", format!("charter/{}", env!("CARGO_PKG_VERSION")))
        .header("X-GitHub-Api-Version", "2022-11-28")
}

fn releases_url(current: &str) -> &'static str {
    if is_prerelease_channel(current) {
        RELEASES_URL
    } else {
        LATEST_STABLE_URL
    }
}

fn is_prerelease_channel(version: &str) -> bool {
    version.contains('-')
}

fn compare(current: &str, release: GithubRelease) -> VersionReport {
    let latest = strip_tag(&release.tag_name);
    match (Version::parse(current), Version::parse(&latest)) {
        (Ok(current_version), Ok(latest_version)) => VersionReport {
            version: current.to_owned(),
            latest: Some(latest),
            update_available: Some(latest_version > current_version),
            url: Some(release.html_url),
            error: None,
        },
        _ => VersionReport {
            version: current.to_owned(),
            latest: None,
            update_available: None,
            url: None,
            error: Some(format!(
                "could not compare `{current}` with GitHub tag `{}`",
                release.tag_name
            )),
        },
    }
}

fn strip_tag(tag: &str) -> String {
    tag.strip_prefix('v').unwrap_or(tag).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prerelease_binaries_use_the_releases_list() {
        assert!(is_prerelease_channel("1.0.0-rc.1"));
        assert_eq!(
            releases_url("1.0.0-rc.1"),
            "https://api.github.com/repos/chartermcp/charter/releases"
        );
    }

    #[test]
    fn stable_binaries_use_the_latest_release() {
        assert!(!is_prerelease_channel("1.0.0"));
        assert_eq!(
            releases_url("1.0.0"),
            "https://api.github.com/repos/chartermcp/charter/releases/latest"
        );
    }

    #[test]
    fn a_newer_github_tag_is_an_update() {
        let report = compare(
            "1.0.0-rc.1",
            GithubRelease {
                tag_name: String::from("v1.0.0-rc.2"),
                html_url: String::from("https://github.com/chartermcp/charter/releases/tag/v1.0.0-rc.2"),
                draft: false,
            },
        );

        assert_eq!(report.latest.as_deref(), Some("1.0.0-rc.2"));
        assert_eq!(report.update_available, Some(true));
    }

    #[test]
    fn the_same_or_older_github_tag_is_not_an_update() {
        let current = compare(
            "1.0.0",
            GithubRelease {
                tag_name: String::from("v1.0.0"),
                html_url: String::from("https://github.com/chartermcp/charter/releases/tag/v1.0.0"),
                draft: false,
            },
        );
        let ahead = compare(
            "1.0.1",
            GithubRelease {
                tag_name: String::from("v1.0.0"),
                html_url: String::from("https://github.com/chartermcp/charter/releases/tag/v1.0.0"),
                draft: false,
            },
        );

        assert_eq!(current.update_available, Some(false));
        assert_eq!(ahead.update_available, Some(false));
        assert_eq!(strip_tag("v1.0.0"), "1.0.0");
    }
}
