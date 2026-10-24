//! Shared site constants. Hosting stays configurable via env.

/// Charter release the site describes. The site is its own crate, so this is
/// bumped by hand alongside the workspace version.
pub const CHARTER_RELEASE: &str = "1.0.0-alpha.1";

/// Date `CHARTER_RELEASE` was tagged, ISO 8601 as Keep a Changelog uses.
/// Must match the latest `## [version] - date` in the root `CHANGELOG.md`
/// (enforced by `changelog` tests). Not shown in UI; the changelog page reads
/// the date from that file.
#[cfg_attr(not(test), allow(dead_code))]
pub const CHARTER_RELEASE_DATE: &str = "2026-10-16";

/// Shared Download target used by every Download button/link.
pub const DOWNLOAD_HREF: &str = "/docs/install/";

/// Production origin for absolute OG URLs when `SITE_ORIGIN` is unset.
pub const DEFAULT_SITE_ORIGIN: &str = "https://charterapp.dev";

pub fn site_origin() -> String {
    std::env::var("SITE_ORIGIN").unwrap_or_else(|_| DEFAULT_SITE_ORIGIN.to_owned())
}

pub fn absolute_url(path: &str) -> String {
    let origin = site_origin();
    let origin = origin.trim_end_matches('/');
    if path.starts_with('/') {
        format!("{origin}{path}")
    } else {
        format!("{origin}/{path}")
    }
}
