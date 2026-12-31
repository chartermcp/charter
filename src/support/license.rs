//! Craft-style license checks: warn on public hosts, stay quiet locally, never refuse to serve.

use std::net::IpAddr;

use laravel::cache;
use laravel::config::app::Environment;
use laravel::http::client::{self, reqwest};
use laravel::prelude::*;
use laravel::task;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::charter::Charter;

const REFRESH_AFTER_SECS: i64 = 3_600;

const DEV_TLDS: &[&str] = &["test", "local", "localhost", "invalid", "example"];
const DEV_LABELS: &[&str] = &[
    "dev",
    "development",
    "staging",
    "stage",
    "test",
    "testing",
    "local",
    "preview",
    "sandbox",
    "qa",
    "uat",
    "demo",
];
const PREVIEW_SUFFIXES: &[&str] = &[
    "ddev.site",
    "ngrok.io",
    "ngrok-free.app",
    "ngrok.app",
    "ngrok.dev",
    "trycloudflare.com",
    "loca.lt",
    "localhost.run",
    "localtunnel.me",
    "serveo.net",
];

/// Whether a host is treated as private/local or as a public deployment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HostClass {
    Private,
    Public,
}

impl HostClass {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }

    #[must_use]
    pub fn is_private(self) -> bool {
        matches!(self, Self::Private)
    }
}

/// License state shared with the console and printed by `license:status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LicenseStatus {
    Licensed,
    Local,
    Missing,
    Unlicensed,
    WrongHost,
    Unverified,
}

impl LicenseStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Licensed => "licensed",
            Self::Local => "local",
            Self::Missing => "missing",
            Self::Unlicensed => "unlicensed",
            Self::WrongHost => "wrongHost",
            Self::Unverified => "unverified",
        }
    }
}

/// Operator-facing license snapshot for one host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseReport {
    pub status: LicenseStatus,
    pub nag: bool,
    pub message: Option<String>,
    pub host: Option<String>,
    pub host_class: HostClass,
    pub last_checked_at: Option<i64>,
    pub cached: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedCheck {
    valid: bool,
    licensed_host: Option<String>,
    reason: String,
    checked_at: i64,
}

#[derive(Debug, Deserialize)]
struct VerifyResponse {
    valid: bool,
    licensed_host: Option<String>,
    reason: Option<String>,
}

#[derive(Serialize)]
struct VerifyRequest<'a> {
    license: &'a str,
    host: &'a str,
    version: &'a str,
}

/// Classify a host string.
///
/// `APP_ENV=testing` stays private while `APP_URL` is a private host, so the default suite
/// never calls the supporting site. Tests that set a public `APP_URL` exercise public-host
/// behavior without leaving `APP_ENV=testing`, which `refresh_database` requires.
#[must_use]
pub fn classify_host(host: &str) -> HostClass {
    if is_private_host(host) {
        return HostClass::Private;
    }

    if is_testing_environment() && deployment_host().as_deref().is_none_or(is_private_host) {
        return HostClass::Private;
    }

    HostClass::Public
}

/// True for loopback, LAN, single-label, and common development or preview hosts.
/// Ports other than 80/443 do not make a host private.
#[must_use]
pub fn is_private_host(host: &str) -> bool {
    let Some(normalized) = normalize_host(host) else {
        return true;
    };

    if normalized == "localhost" || normalized.ends_with(".localhost") {
        return true;
    }

    if normalized.parse::<IpAddr>().is_ok() {
        return true;
    }

    if !normalized.contains('.') {
        return true;
    }

    if normalized.rsplit('.').next().is_some_and(|tld| DEV_TLDS.contains(&tld)) {
        return true;
    }

    // Skip the TLD so a public `.dev` host is not treated as a development subdomain...
    if normalized
        .split('.')
        .rev()
        .skip(1)
        .any(|label| DEV_LABELS.contains(&label))
    {
        return true;
    }

    PREVIEW_SUFFIXES
        .iter()
        .any(|suffix| host_has_suffix(&normalized, suffix))
}

/// Host used at boot and from the CLI: `CHARTER_BASE_URL`, then `APP_URL`.
#[must_use]
pub fn deployment_host() -> Option<String> {
    let config = laravel::config();
    config
        .section::<Charter>()
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .and_then(host_from_url)
        .or_else(|| host_from_url(&config.app.url))
}

/// Current license snapshot for a host, verifying inline when the cached check is stale.
pub async fn report_for_host(host: &str) -> LicenseReport {
    evaluate(host, Refresh::Inline)
        .await
        .unwrap_or_else(|error| failed_report(host, &error))
}

/// Cached license snapshot for an HTTP request host. A stale or missing check refreshes in the
/// background, so the request never waits on the license server.
pub async fn cached_report_for_host(host: &str) -> LicenseReport {
    evaluate(host, Refresh::Background)
        .await
        .unwrap_or_else(|error| failed_report(host, &error))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refresh {
    Inline,
    Background,
}

fn failed_report(host: &str, error: &laravel::Error) -> LicenseReport {
    tracing::warn!(error = %error, "license check failed");
    fallback_report(host)
}

/// Snapshot for boot and `license:status`, using the configured deployment host.
pub async fn report_for_deployment() -> LicenseReport {
    let host = deployment_host().unwrap_or_default();
    report_for_host(&host).await
}

/// On serve and other long-running commands, refresh a public-host license and warn if needed.
pub async fn warn_if_unlicensed_on_boot() {
    if is_testing_environment() || !is_long_running_process() {
        return;
    }

    let report = report_for_deployment().await;
    if report.nag {
        tracing::warn!(
            host = report.host.as_deref().unwrap_or(""),
            status = report.status.as_str(),
            message = report
                .message
                .as_deref()
                .unwrap_or("this public host needs a valid CHARTER_LICENSE from chartermcp.com"),
            "public host is missing a valid Charter license"
        );
    }
}

async fn evaluate(host: &str, refresh: Refresh) -> laravel::Result<LicenseReport> {
    let normalized = normalize_host(host);
    let class = classify_host(host);

    if class.is_private() {
        return Ok(LicenseReport {
            status: LicenseStatus::Local,
            nag: false,
            message: None,
            host: normalized,
            host_class: class,
            last_checked_at: None,
            cached: false,
        });
    }

    let Some(license) = laravel::config()
        .section::<Charter>()
        .license_token()
        .map(str::to_owned)
    else {
        return Ok(public_report(LicenseStatus::Missing, normalized, None, false));
    };

    let host_name = normalized.as_deref().unwrap_or("");
    let cache_key = cache_key(&license, host_name);
    let cached = cache::get::<CachedCheck>(&cache_key).await?;
    let now = laravel::now().timestamp().as_second();

    if let Some(entry) = cached.as_ref()
        && now.saturating_sub(entry.checked_at) < REFRESH_AFTER_SECS
    {
        return Ok(report_from_check(entry, normalized, true));
    }

    let checked = match refresh {
        Refresh::Inline => refresh_check(&license, host_name, &cache_key, now).await?,
        Refresh::Background => {
            refresh_in_background(&license, host_name, &cache_key).await?;
            None
        }
    };

    Ok(match (checked, cached) {
        (Some(entry), _) => report_from_check(&entry, normalized, false),
        (None, Some(entry)) => report_from_check(&entry, normalized, true),
        (None, None) if refresh == Refresh::Background && !cache::has(&failure_key(&cache_key)).await? => {
            // The first check is still running, so there is no failure to report yet...
            LicenseReport {
                nag: false,
                message: None,
                ..public_report(LicenseStatus::Unverified, normalized, None, false)
            }
        }
        (None, None) => public_report(LicenseStatus::Unverified, normalized, None, false),
    })
}

async fn refresh_in_background(license: &str, host: &str, cache_key: &str) -> laravel::Result<()> {
    if !cache::add(&format!("{cache_key}:cooldown"), true, 5.minutes()).await? {
        return Ok(());
    }

    let (license, host, cache_key) = (license.to_owned(), host.to_owned(), cache_key.to_owned());
    let started = task::background(async move {
        let now = laravel::now().timestamp().as_second();
        refresh_check(&license, &host, &cache_key, now).await?;
        Ok(())
    });
    if let Err(error) = started {
        tracing::warn!(error = %error, "could not start license refresh");
    }

    Ok(())
}

/// Verify with the license server and cache the answer. `None` when the server gave no answer.
async fn refresh_check(license: &str, host: &str, cache_key: &str, now: i64) -> laravel::Result<Option<CachedCheck>> {
    match verify_remote(license, host).await {
        Ok(response) => {
            let entry = CachedCheck {
                valid: response.valid,
                licensed_host: response.licensed_host,
                reason: response.reason.unwrap_or_else(|| {
                    if response.valid {
                        String::from("ok")
                    } else {
                        String::from("unlicensed")
                    }
                }),
                checked_at: now,
            };
            cache::put(cache_key, &entry, 30.days()).await?;
            Ok(Some(entry))
        }
        Err(error) => {
            tracing::warn!(
                host = host,
                error = %error,
                "license verification request failed"
            );
            cache::put(&failure_key(cache_key), true, 1.day()).await?;
            Ok(None)
        }
    }
}

fn failure_key(cache_key: &str) -> String {
    format!("{cache_key}:failed")
}

async fn verify_remote(license: &str, host: &str) -> laravel::Result<VerifyResponse> {
    let url = laravel::config().section::<Charter>().license_verify_url.clone();
    let response = client::post(&url)
        .timeout(3.seconds())
        .configure_transport(|transport| transport.redirect(reqwest::redirect::Policy::none()))
        .accept_json()
        .json(VerifyRequest {
            license,
            host,
            version: env!("CARGO_PKG_VERSION"),
        })
        .await?;

    if !response.successful() {
        return Err(laravel::Error::msg(format!(
            "license verify returned {}",
            response.status()
        )));
    }

    response.json().map_err(Into::into)
}

fn report_from_check(entry: &CachedCheck, host: Option<String>, cached: bool) -> LicenseReport {
    let status = status_from_check(entry, host.as_deref().unwrap_or(""));
    public_report(status, host, Some(entry.checked_at), cached)
}

fn status_from_check(entry: &CachedCheck, host: &str) -> LicenseStatus {
    if entry.valid && host_matches_license(host, entry.licensed_host.as_deref()) {
        return LicenseStatus::Licensed;
    }

    match entry.reason.as_str() {
        "wrong_host" => LicenseStatus::WrongHost,
        "unknown" | "unlicensed" => LicenseStatus::Unlicensed,
        _ if entry.valid => LicenseStatus::WrongHost,
        _ => LicenseStatus::Unlicensed,
    }
}

fn host_matches_license(host: &str, licensed_host: Option<&str>) -> bool {
    let Some(licensed) = licensed_host.map(str::trim).filter(|value| !value.is_empty()) else {
        return true;
    };
    let Some(licensed) = normalize_host(licensed) else {
        return false;
    };
    let Some(current) = normalize_host(host) else {
        return false;
    };

    current == licensed || host_has_suffix(&current, &licensed)
}

fn public_report(
    status: LicenseStatus,
    host: Option<String>,
    last_checked_at: Option<i64>,
    cached: bool,
) -> LicenseReport {
    let nag = !matches!(status, LicenseStatus::Licensed | LicenseStatus::Local);
    LicenseReport {
        status,
        nag,
        message: nag.then(|| nag_message(status, host.as_deref())),
        host,
        host_class: HostClass::Public,
        last_checked_at,
        cached,
    }
}

fn fallback_report(host: &str) -> LicenseReport {
    let class = classify_host(host);
    if class.is_private() {
        return LicenseReport {
            status: LicenseStatus::Local,
            nag: false,
            message: None,
            host: normalize_host(host),
            host_class: class,
            last_checked_at: None,
            cached: false,
        };
    }

    public_report(LicenseStatus::Unverified, normalize_host(host), None, false)
}

fn nag_message(status: LicenseStatus, host: Option<&str>) -> String {
    let host = host.unwrap_or("this host");
    match status {
        LicenseStatus::Missing => {
            format!("This public host ({host}) needs a valid CHARTER_LICENSE from chartermcp.com.")
        }
        LicenseStatus::Unlicensed => {
            format!("CHARTER_LICENSE is not licensed for {host}. Purchase or bind a license at chartermcp.com.")
        }
        LicenseStatus::WrongHost => format!(
            "CHARTER_LICENSE is bound to a different host than {host}. Bind it to this domain at chartermcp.com."
        ),
        LicenseStatus::Unverified => format!(
            "Charter could not verify CHARTER_LICENSE for public host {host}. Check connectivity to chartermcp.com."
        ),
        LicenseStatus::Licensed | LicenseStatus::Local => String::new(),
    }
}

fn cache_key(license: &str, host: &str) -> String {
    let digest = Sha256::digest(format!("{license}\n{host}").as_bytes());
    format!("charter:license:{}", hex_digest(&digest))
}

fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn is_testing_environment() -> bool {
    matches!(laravel::config().app.env, Environment::Testing)
}

fn is_long_running_process() -> bool {
    is_long_running_for(std::env::args_os())
}

fn is_long_running_for(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> bool {
    let command = args
        .into_iter()
        .skip(1)
        .find(|arg| !arg.as_ref().to_string_lossy().starts_with('-'));

    match command.as_ref().map(|arg| arg.as_ref().to_string_lossy()) {
        None => true,
        Some(command) => matches!(command.as_ref(), "serve" | "mcp:stdio" | "queue:work" | "schedule:work"),
    }
}

fn host_has_suffix(host: &str, suffix: &str) -> bool {
    host == suffix || host.strip_suffix(suffix).is_some_and(|prefix| prefix.ends_with('.'))
}

/// Normalize a Host header or URL host: lowercase, strip trailing dots, drop the port.
#[must_use]
pub fn normalize_host(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }

    if let Some(rest) = host.strip_prefix('[') {
        let (inside, _) = rest.split_once(']')?;
        return Some(inside.to_string());
    }

    if host.matches(':').count() == 1
        && let Some((name, port)) = host.rsplit_once(':')
        && port.chars().all(|ch| ch.is_ascii_digit())
    {
        return Some(name.to_string());
    }

    Some(host)
}

fn host_from_url(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }

    let without_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = without_scheme.split(['/', '?', '#']).next().unwrap_or(without_scheme);
    let host = authority.rsplit_once('@').map(|(_, host)| host).unwrap_or(authority);
    normalize_host(host)
}

#[cfg(test)]
mod tests {
    use super::{host_from_url, host_matches_license, is_long_running_for, is_private_host, normalize_host};

    #[test]
    fn private_hosts_include_loopback_ips_dev_tlds_and_preview_suffixes() {
        for host in [
            "localhost",
            "localhost:8000",
            "app.localhost",
            "charter",
            "127.0.0.1",
            "127.0.0.1:8000",
            "::1",
            "[::1]:8000",
            "api.test",
            "charter.local",
            "app.invalid",
            "docs.example",
            "dev.charter.dev",
            "staging.example.com",
            "preview.chartermcp.com",
            "sandbox.example.com",
            "foo.ddev.site",
            "abc.ngrok.io",
            "tunnel.ngrok-free.app",
        ] {
            assert!(is_private_host(host), "{host} should be private");
        }
    }

    #[test]
    fn public_hosts_stay_public_even_on_nonstandard_ports() {
        for host in [
            "charter.example.com",
            "api.chartermcp.com",
            "chartermcp.com",
            "charter.example.com:8000",
            "example.com:8443",
        ] {
            assert!(!is_private_host(host), "{host} should be public");
        }
    }

    #[test]
    fn subdomains_of_a_licensed_host_match() {
        assert!(host_matches_license("charter.example.com", Some("charter.example.com")));
        assert!(host_matches_license(
            "api.charter.example.com",
            Some("charter.example.com")
        ));
        assert!(!host_matches_license("other.example.com", Some("charter.example.com")));
        assert!(!host_matches_license(
            "notcharter.example.com",
            Some("charter.example.com")
        ));
    }

    #[test]
    fn host_normalization_strips_ports_and_url_syntax() {
        assert_eq!(normalize_host("Example.COM:443").as_deref(), Some("example.com"));
        assert_eq!(
            host_from_url("https://charter.example.com:8443/console").as_deref(),
            Some("charter.example.com")
        );
    }

    #[test]
    fn serve_and_long_running_commands_are_detected() {
        assert!(is_long_running_for(["charter"]));
        assert!(is_long_running_for(["charter", "serve"]));
        assert!(is_long_running_for(["charter", "mcp:stdio"]));
        assert!(!is_long_running_for(["charter", "license:status"]));
        assert!(!is_long_running_for(["charter", "new"]));
    }
}
