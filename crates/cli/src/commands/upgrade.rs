//! `charter upgrade`: replace this binary with a published release.
//!
//! The release list is `https://downloads.charterapp.dev/latest.json`. A
//! version argument skips that file and installs the requested release.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Read;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use sha2::Digest;
use sha2::Sha256;

use crate::output;

/// Published Linux archives are musl builds. `std::env::consts::ARCH` does not
/// say musl versus glibc, so the release name is fixed here.
const LINUX_X64: &str = "x86_64-unknown-linux-musl";
const LINUX_ARM64: &str = "aarch64-unknown-linux-musl";
const MACOS_ARM64: &str = "aarch64-apple-darwin";
const MACOS_X64: &str = "x86_64-apple-darwin";

const DOWNLOADS_ORIGIN: &str = "https://downloads.charterapp.dev";
const DOWNLOADS_HOST: &str = "downloads.charterapp.dev";
const CHECKSUMS_NAME: &str = "SHA256SUMS";

const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;

const STATUS_INSTALLED: &str = "installed";
const STATUS_UP_TO_DATE: &str = "up_to_date";
const STATUS_AHEAD: &str = "ahead";

const EXAMPLES: &str = "\
Examples:
  charter upgrade
  charter upgrade 1.2.0
  charter upgrade v1.2.0
  charter upgrade --json
  CHARTER_DOWNLOADS_URL=https://downloads.example charter upgrade";

/// Replace this charter binary with a published release
///
/// With no version, fetches https://downloads.charterapp.dev/latest.json and
/// installs that release when it is newer than this binary. Pass a version to
/// install that release instead, including an older one.
///
/// The archive is chosen for this machine: Linux musl or macOS, x86_64 or
/// aarch64. SHA256SUMS is checked before the running binary is replaced.
/// Homebrew installs are left alone.
///
/// CHARTER_DOWNLOADS_URL overrides the download origin. It is not
/// CHARTER_BASE_URL, which is the API's public address.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct UpgradeArgs {
    /// Version to install, such as 1.2.0 or v1.2.0
    ///
    /// Omit to use the version in latest.json. An explicit version is
    /// installed even when it is not newer than this binary.
    #[arg(value_name = "VERSION", value_parser = canonical_version)]
    version: Option<String>,
}

impl UpgradeArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        let from_env = std::env::var("CHARTER_DOWNLOADS_URL").ok();
        let downloads = parse_downloads(from_env.as_deref())?;
        let target = release_target(std::env::consts::OS, std::env::consts::ARCH)?;
        let current = env!("CARGO_PKG_VERSION");
        let dest = installed_path()?;
        if package_manager_owned(&dest) {
            return Err(crate::CliError::new(
                crate::Code::UpgradePackageManager,
                "this install is managed by Homebrew",
            )
            .with_detail(dest.display().to_string())
            .with_step("Run `brew upgrade --cask charter`."));
        }

        let client = http_client()?;
        let decision = match self.version.as_deref() {
            Some(version) => explicit_release(&downloads, target, current, version)?,
            None => published_release(&client, &downloads, target, current)?,
        };
        if let Decision::Install {
            version, target, ..
        } = &decision
        {
            if !ctx.json {
                output::status(format_args!("Downloading Charter {version} ({target})"))?;
            }
        }
        let report = execute(&client, &downloads, &decision, &dest)?;
        if ctx.json {
            crate::json::print(&report)
        } else {
            output::status(format_args!("{}", report_line(&report)))
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Keep {
        status: &'static str,
        current: String,
        published: String,
        target: &'static str,
    },
    Install {
        current: String,
        version: String,
        target: &'static str,
        archive_name: String,
        archive_url: String,
        checksum_url: String,
    },
}

#[derive(Debug, serde::Serialize)]
struct Report {
    status: &'static str,
    from: String,
    to: String,
    target: String,
    path: Option<String>,
}

#[derive(Debug)]
struct Downloads {
    origin: String,
    host: String,
    port: u16,
    scheme: String,
}

impl Downloads {
    fn is_official(&self) -> bool {
        self.scheme == "https" && self.host == DOWNLOADS_HOST && self.port == 443
    }
}

#[derive(serde::Deserialize)]
struct LatestManifest {
    version: String,
    tag: String,
    base_url: String,
    assets: BTreeMap<String, String>,
    checksums: String,
}

fn http_client() -> crate::Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent(concat!("charter/", env!("CARGO_PKG_VERSION"), " upgrade"))
        .build()
        .map_err(|err| {
            crate::CliError::new(
                crate::Code::RuntimeInternal,
                "could not build an HTTP client",
            )
            .with_detail(err.to_string())
        })
}

fn release_target(os: &str, arch: &str) -> crate::Result<&'static str> {
    let target = match (os, arch) {
        ("linux", "x86_64") => LINUX_X64,
        ("linux", "aarch64") => LINUX_ARM64,
        ("macos", "aarch64") => MACOS_ARM64,
        ("macos", "x86_64") => MACOS_X64,
        _ => {
            return Err(crate::CliError::new(
                crate::Code::RuntimeInternal,
                format!("unsupported platform {os}/{arch}"),
            )
            .with_step(
                "Charter publishes Linux (x86_64 and aarch64) and macOS (Apple silicon and Intel).",
            ));
        }
    };
    Ok(target)
}

fn installed_path() -> crate::Result<PathBuf> {
    let exe = std::env::current_exe().map_err(|err| {
        crate::CliError::new(
            crate::Code::FileNotFound,
            "could not find the running charter binary",
        )
        .with_detail(err.to_string())
    })?;
    Ok(std::fs::canonicalize(&exe).unwrap_or(exe))
}

/// Homebrew's cask owns the file. Replacing it would fight the next `brew upgrade`.
fn package_manager_owned(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.contains("/Caskroom/")
        || text.contains("/Cellar/")
        || text.contains("/homebrew/")
        || text.contains("/linuxbrew/")
}

fn parse_downloads(raw: Option<&str>) -> crate::Result<Downloads> {
    let text = raw.map(str::trim).filter(|value| !value.is_empty());
    let text = text.unwrap_or(DOWNLOADS_ORIGIN);
    let url = reqwest::Url::parse(text).map_err(|err| invalid_downloads(err.to_string()))?;
    if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() {
        return Err(invalid_downloads(
            "the origin must not include a user, query, or fragment",
        ));
    }
    let path = url.path();
    if path != "/" && !path.is_empty() {
        return Err(invalid_downloads(
            "the origin must not include a path; latest.json is fetched from the root",
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| invalid_downloads("the origin has no host"))?
        .to_owned();
    let scheme = url.scheme();
    match scheme {
        "https" => {}
        "http" if is_loopback(&host) => {}
        "http" => {
            return Err(invalid_downloads(
                "http is only accepted for localhost and loopback",
            ));
        }
        _ => return Err(invalid_downloads("the origin must be https")),
    }
    let port = url
        .port_or_known_default()
        .ok_or_else(|| invalid_downloads("the origin has no port"))?;
    Ok(Downloads {
        origin: format_origin(&url, &host),
        host,
        port,
        scheme: scheme.to_owned(),
    })
}

fn format_origin(url: &reqwest::Url, host: &str) -> String {
    let bracketed = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let scheme = url.scheme();
    let mut origin = format!("{scheme}://{bracketed}");
    if let Some(port) = url.port() {
        origin.push(':');
        origin.push_str(&port.to_string());
    }
    origin
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host == "127.0.0.1" || host == "::1"
}

fn explicit_release(
    downloads: &Downloads,
    target: &'static str,
    current: &str,
    version: &str,
) -> crate::Result<Decision> {
    let archive_name = archive_name(version, target);
    let archive_url = endpoint(downloads, &format!("v{version}/{archive_name}"))?;
    let checksum_url = endpoint(downloads, &format!("v{version}/{CHECKSUMS_NAME}"))?;
    Ok(Decision::Install {
        current: current.to_owned(),
        version: version.to_owned(),
        target,
        archive_name,
        archive_url,
        checksum_url,
    })
}

fn published_release(
    client: &reqwest::blocking::Client,
    downloads: &Downloads,
    target: &'static str,
    current: &str,
) -> crate::Result<Decision> {
    let manifest_url = endpoint(downloads, "latest.json")?;
    let body = download(client, downloads, &manifest_url, MAX_MANIFEST_BYTES)?;
    let manifest: LatestManifest = serde_json::from_slice(&body)
        .map_err(|err| bad_manifest("could not parse latest.json").with_detail(err.to_string()))?;
    let published = canonical_version(&manifest.version).map_err(|err| {
        bad_manifest("latest.json version is not a semantic version").with_detail(err)
    })?;
    let expected_tag = format!("v{published}");
    if manifest.tag != expected_tag {
        return Err(
            bad_manifest("latest.json tag does not match its version").with_detail(format!(
                "tag {}, version {}",
                manifest.tag, manifest.version
            )),
        );
    }
    let archive_name = archive_name(&published, target);
    match manifest.assets.get(target) {
        Some(name) if name == &archive_name => {}
        Some(name) => {
            return Err(
                bad_manifest("latest.json names a different archive for this platform")
                    .with_detail(format!("expected {archive_name}, got {name}")),
            );
        }
        None => {
            return Err(crate::CliError::new(
                crate::Code::RuntimeInternal,
                format!("no published build for {target}"),
            )
            .with_step(
                "Charter publishes Linux (x86_64 and aarch64) and macOS (Apple silicon and Intel).",
            ));
        }
    }
    if manifest.checksums != CHECKSUMS_NAME {
        return Err(bad_manifest("latest.json checksum file is not SHA256SUMS")
            .with_detail(manifest.checksums));
    }

    match compare_versions(current, &published)? {
        Ordering::Less => {
            let archive_url = file_url(downloads, &manifest.base_url, &archive_name)?;
            let checksum_url = file_url(downloads, &manifest.base_url, CHECKSUMS_NAME)?;
            Ok(Decision::Install {
                current: current.to_owned(),
                version: published,
                target,
                archive_name,
                archive_url,
                checksum_url,
            })
        }
        Ordering::Equal => Ok(Decision::Keep {
            status: STATUS_UP_TO_DATE,
            current: current.to_owned(),
            published,
            target,
        }),
        Ordering::Greater => Ok(Decision::Keep {
            status: STATUS_AHEAD,
            current: current.to_owned(),
            published,
            target,
        }),
    }
}

fn execute(
    client: &reqwest::blocking::Client,
    downloads: &Downloads,
    decision: &Decision,
    dest: &Path,
) -> crate::Result<Report> {
    let Decision::Install {
        current,
        version,
        target,
        archive_name,
        archive_url,
        checksum_url,
    } = decision
    else {
        return Ok(keep_report(decision));
    };

    let archive = download(client, downloads, archive_url, MAX_ARCHIVE_BYTES)?;
    let sums = download(client, downloads, checksum_url, MAX_MANIFEST_BYTES)?;
    let sums = String::from_utf8(sums).map_err(|_| {
        crate::CliError::new(crate::Code::RuntimeInternal, "SHA256SUMS is not valid text")
    })?;
    verify_checksum(&sums, archive_name, &archive)?;
    let binary = extract_charter(&archive)?;
    replace_executable(dest, &binary)?;
    Ok(Report {
        status: STATUS_INSTALLED,
        from: current.clone(),
        to: version.clone(),
        target: (*target).to_owned(),
        path: Some(dest.display().to_string()),
    })
}

fn keep_report(decision: &Decision) -> Report {
    match decision {
        Decision::Keep {
            status,
            current,
            published,
            target,
        } => Report {
            status,
            from: current.clone(),
            to: published.clone(),
            target: (*target).to_owned(),
            path: None,
        },
        Decision::Install { .. } => Report {
            status: STATUS_INSTALLED,
            from: String::new(),
            to: String::new(),
            target: String::new(),
            path: None,
        },
    }
}

fn report_line(report: &Report) -> String {
    match report.status {
        STATUS_INSTALLED => match report.path.as_deref() {
            Some(path) if report.from == report.to => {
                format!("Reinstalled Charter {} at {path}", report.to)
            }
            Some(path) => {
                format!(
                    "Installed Charter {} at {path} (was {})",
                    report.to, report.from
                )
            }
            None => format!("Installed Charter {}", report.to),
        },
        STATUS_AHEAD => format!(
            "Charter {} is newer than the published release {}",
            report.from, report.to
        ),
        _ => format!("Charter {} is up to date", report.from),
    }
}

fn archive_name(version: &str, target: &str) -> String {
    format!("charter-{version}-{target}.tar.gz")
}

fn endpoint(downloads: &Downloads, path: &str) -> crate::Result<String> {
    if path
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(rejected_url(path));
    }
    let url = format!("{}/{path}", downloads.origin);
    ensure_url(&url, downloads)?;
    Ok(url)
}

fn file_url(downloads: &Downloads, base_url: &str, name: &str) -> crate::Result<String> {
    if !file_name_ok(name) {
        return Err(
            bad_manifest("release file name is not a single path segment").with_detail(name),
        );
    }
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/{name}");
    ensure_url(&url, downloads)?;
    Ok(url)
}

fn file_name_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
}

fn ensure_url(url: &str, downloads: &Downloads) -> crate::Result<()> {
    let parsed = reqwest::Url::parse(url).map_err(|_| rejected_url(url))?;
    if !url_allowed(&parsed, downloads) {
        return Err(rejected_url(url));
    }
    Ok(())
}

fn url_allowed(url: &reqwest::Url, downloads: &Downloads) -> bool {
    if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let Some(port) = url.port_or_known_default() else {
        return false;
    };
    let on_origin =
        url.scheme() == downloads.scheme && host == downloads.host && port == downloads.port;
    let on_official = url.scheme() == "https" && host == DOWNLOADS_HOST && port == 443;
    if downloads.is_official() {
        on_official
    } else {
        on_origin || on_official
    }
}

fn download(
    client: &reqwest::blocking::Client,
    downloads: &Downloads,
    url: &str,
    limit: u64,
) -> crate::Result<Vec<u8>> {
    ensure_url(url, downloads)?;
    let response = client
        .get(url)
        .send()
        .map_err(|err| download_failed(url, &err))?;
    ensure_url(response.url().as_str(), downloads)?;
    let status = response.status();
    if !status.is_success() {
        return Err(unexpected_status(url, status));
    }
    if response.content_length().is_some_and(|len| len > limit) {
        return Err(too_large(url));
    }
    let mut body = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut body)
        .map_err(|err| {
            crate::CliError::new(crate::Code::RuntimeInternal, "the download ended early")
                .with_detail(format!("{url}: {err}"))
                .with_step("Check the network, then run `charter upgrade` again.")
        })?;
    if u64::try_from(body.len()).unwrap_or(u64::MAX) > limit {
        return Err(too_large(url));
    }
    Ok(body)
}

fn verify_checksum(sums: &str, archive_name: &str, bytes: &[u8]) -> crate::Result<()> {
    let expected = expected_checksum(sums, archive_name)?;
    let actual = sha256_hex(bytes);
    if expected != actual {
        return Err(crate::CliError::new(
            crate::Code::RuntimeInternal,
            format!("checksum mismatch for {archive_name}"),
        )
        .with_detail(format!("expected {expected}, got {actual}"))
        .with_step("Run `charter upgrade` again. If it still fails, install from https://charterapp.dev/install.sh."));
    }
    Ok(())
}

fn expected_checksum(sums: &str, archive_name: &str) -> crate::Result<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        if parts.next().is_some() {
            continue;
        }
        let name = name.strip_prefix('*').unwrap_or(name);
        let name = name.strip_prefix("./").unwrap_or(name);
        if name != archive_name {
            continue;
        }
        if !is_sha256_hex(hash) {
            return Err(crate::CliError::new(
                crate::Code::RuntimeInternal,
                format!("SHA256SUMS entry for {archive_name} is not a sha256"),
            ));
        }
        return Ok(hash.to_ascii_lowercase());
    }
    Err(crate::CliError::new(
        crate::Code::RuntimeInternal,
        format!("SHA256SUMS has no entry for {archive_name}"),
    ))
}

fn is_sha256_hex(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

fn extract_charter(archive: &[u8]) -> crate::Result<Vec<u8>> {
    let decoder = flate2::read::GzDecoder::new(std::io::Cursor::new(archive));
    let mut tar = tar::Archive::new(decoder);
    let entries = tar.entries().map_err(archive_invalid)?;
    for entry in entries {
        let mut entry = entry.map_err(archive_invalid)?;
        let path = entry.path().map_err(archive_invalid)?;
        if !is_charter_member(path.as_ref()) || !entry.header().entry_type().is_file() {
            continue;
        }
        let mut binary = Vec::new();
        let copied = std::io::copy(&mut (&mut entry).take(MAX_ARCHIVE_BYTES + 1), &mut binary)
            .map_err(archive_invalid)?;
        if copied == 0 || copied > MAX_ARCHIVE_BYTES {
            return Err(crate::CliError::new(
                crate::Code::RuntimeInternal,
                "the release archive contained an unexpected charter binary",
            ));
        }
        return Ok(binary);
    }
    Err(crate::CliError::new(
        crate::Code::RuntimeInternal,
        "the release archive did not contain a charter binary",
    ))
}

fn is_charter_member(path: &Path) -> bool {
    let mut file_name = None;
    for component in path.components() {
        match component {
            Component::Normal(name) => file_name = Some(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    file_name == Some(std::ffi::OsStr::new("charter"))
}

fn replace_executable(dest: &Path, bytes: &[u8]) -> crate::Result<()> {
    let tmp_path = temp_path(dest)?;
    let mut tmp = TempBinary {
        path: tmp_path,
        armed: true,
    };
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&tmp.path)
            .map_err(|err| io_unwritable(dest, &err))?;
        file.write_all(bytes)
            .map_err(|err| io_unwritable(dest, &err))?;
        file.sync_all().map_err(|err| io_unwritable(dest, &err))?;
    }
    std::fs::set_permissions(&tmp.path, std::fs::Permissions::from_mode(0o755))
        .map_err(|err| io_unwritable(dest, &err))?;
    std::fs::rename(&tmp.path, dest).map_err(|err| io_unwritable(dest, &err))?;
    tmp.armed = false;
    Ok(())
}

fn temp_path(dest: &Path) -> crate::Result<PathBuf> {
    let parent = dest
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| {
            crate::CliError::new(
                crate::Code::FileInvalidPath,
                "the charter binary has no directory",
            )
            .with_detail(dest.display().to_string())
        })?;
    let name = dest.file_name().ok_or_else(|| {
        crate::CliError::new(
            crate::Code::FileInvalidPath,
            "the charter binary has no file name",
        )
        .with_detail(dest.display().to_string())
    })?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let mut file_name = std::ffi::OsString::from(".");
    file_name.push(name);
    file_name.push(format!(".upgrade-{}-{nanos}", std::process::id()));
    Ok(parent.join(file_name))
}

struct TempBinary {
    path: PathBuf,
    armed: bool,
}

impl Drop for TempBinary {
    fn drop(&mut self) {
        if self.armed {
            drop(std::fs::remove_file(&self.path));
        }
    }
}

fn compare_versions(current: &str, published: &str) -> crate::Result<Ordering> {
    let current = semver::Version::parse(current).map_err(|_| {
        crate::CliError::new(
            crate::Code::RuntimeInternal,
            "this binary's version is not a semantic version",
        )
        .with_detail(current.to_owned())
    })?;
    let published = semver::Version::parse(published).map_err(|_| {
        bad_manifest("latest.json version is not a semantic version")
            .with_detail(published.to_owned())
    })?;
    Ok(current.cmp(&published))
}

fn canonical_version(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let version = semver::Version::parse(stripped)
        .map_err(|_| format!("version must look like 1.2.0 or v1.2.0, not {raw}"))?;
    if !version.build.is_empty() {
        return Err("version must not include build metadata".to_owned());
    }
    Ok(version.to_string())
}

fn invalid_downloads(detail: impl Into<String>) -> crate::CliError {
    crate::CliError::new(
        crate::Code::ConfigInvalidEnv,
        "CHARTER_DOWNLOADS_URL is not a downloads origin",
    )
    .with_detail(detail)
    .with_step("Set CHARTER_DOWNLOADS_URL to an https origin with no path, or unset it.")
}

fn bad_manifest(summary: &str) -> crate::CliError {
    crate::CliError::new(crate::Code::RuntimeInternal, summary).with_step(
        "Run `charter upgrade` again. If it still fails, install from https://charterapp.dev/install.sh.",
    )
}

fn rejected_url(url: &str) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RuntimeInternal,
        "refusing to download from an unexpected URL",
    )
    .with_detail(url.to_owned())
    .with_step("Unset CHARTER_DOWNLOADS_URL, or point it at a mirror you trust.")
}

fn download_failed(url: &str, err: &reqwest::Error) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RuntimeInternal,
        "could not download the release",
    )
    .with_detail(format!("{url}: {err}"))
    .with_step("Check the network, then run `charter upgrade` again.")
}

fn unexpected_status(url: &str, status: reqwest::StatusCode) -> crate::CliError {
    let summary = if status.as_u16() == 404 {
        "that release was not found"
    } else {
        "could not download the release"
    };
    crate::CliError::new(crate::Code::RuntimeInternal, summary)
        .with_detail(format!("{url} returned {status}"))
        .with_step("Check the version, then run `charter upgrade` again.")
}

fn too_large(url: &str) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RuntimeInternal,
        "the download is larger than expected",
    )
    .with_detail(url.to_owned())
}

fn archive_invalid(err: impl std::fmt::Display) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RuntimeInternal,
        "the release archive is not a valid tar.gz",
    )
    .with_detail(err.to_string())
}

fn io_unwritable(path: &Path, err: &std::io::Error) -> crate::CliError {
    let code = if err.kind() == std::io::ErrorKind::PermissionDenied {
        crate::Code::FileUnwritable
    } else {
        crate::Code::RuntimeInternal
    };
    crate::CliError::new(code, format!("could not replace {}", path.display()))
        .with_detail(err.to_string())
        .with_step(
            "Re-run with permission to write that binary, or reinstall from https://charterapp.dev/install.sh.",
        )
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use std::collections::HashMap;
    use std::io::Read;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering as AtomicOrdering;
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[derive(Parser, Debug)]
    struct OnlyUpgrade {
        #[command(flatten)]
        args: UpgradeArgs,
    }

    #[test]
    fn the_derive_is_well_formed() {
        <UpgradeArgs as clap::Args>::augment_args(clap::Command::new("upgrade")).debug_assert();
    }

    #[test]
    fn upgrade_is_routed_from_the_real_command_tree() {
        let cli = crate::args::Cli::try_parse_from(["charter", "upgrade"]).expect("parse");

        assert!(matches!(
            cli.command,
            crate::args::Command::Upgrade(args) if args.version.is_none()
        ));
    }

    #[test]
    fn a_version_argument_is_canonical() {
        let cli =
            crate::args::Cli::try_parse_from(["charter", "upgrade", "v1.2.0"]).expect("parse");

        assert!(matches!(
            cli.command,
            crate::args::Command::Upgrade(args) if args.version.as_deref() == Some("1.2.0")
        ));
    }

    #[test]
    fn a_partial_version_is_rejected() {
        let err = OnlyUpgrade::try_parse_from(["upgrade", "1.2"]).unwrap_err();

        let text = err.to_string();
        assert!(text.contains("1.2.0"), "{text}");
    }

    #[test]
    fn build_metadata_is_rejected() {
        let err = canonical_version("1.2.0+g1").unwrap_err();

        assert!(err.contains("build metadata"), "{err}");
    }

    #[test]
    fn release_targets_match_the_published_archives() {
        assert_eq!(release_target("linux", "x86_64").unwrap(), LINUX_X64);
        assert_eq!(release_target("linux", "aarch64").unwrap(), LINUX_ARM64);
        assert_eq!(release_target("macos", "aarch64").unwrap(), MACOS_ARM64);
        assert_eq!(release_target("macos", "x86_64").unwrap(), MACOS_X64);
        assert!(release_target("windows", "x86_64").is_err());
        assert!(release_target("linux", "arm").is_err());
    }

    #[test]
    fn prereleases_sort_before_the_final_release() {
        assert_eq!(
            compare_versions("1.0.0-alpha.3", "1.0.0-alpha.4").unwrap(),
            Ordering::Less
        );
        assert_eq!(
            compare_versions("1.0.0-alpha.4", "1.0.0").unwrap(),
            Ordering::Less
        );
        assert_eq!(
            compare_versions("1.0.0", "1.0.0-alpha.5").unwrap(),
            Ordering::Greater
        );
        assert_eq!(compare_versions("1.2.0", "1.2.0").unwrap(), Ordering::Equal);
    }

    #[test]
    fn the_default_origin_is_the_download_host() {
        let downloads = parse_downloads(None).unwrap();

        assert_eq!(downloads.origin, DOWNLOADS_ORIGIN);
        assert!(downloads.is_official());
    }

    #[test]
    fn an_empty_override_keeps_the_default_origin() {
        let downloads = parse_downloads(Some("  ")).unwrap();

        assert!(downloads.is_official());
    }

    #[test]
    fn a_mirror_origin_is_accepted() {
        let downloads = parse_downloads(Some("https://downloads.example/")).unwrap();

        assert_eq!(downloads.origin, "https://downloads.example");
        assert!(!downloads.is_official());
    }

    #[test]
    fn loopback_http_is_accepted_for_tests() {
        let downloads = parse_downloads(Some("http://127.0.0.1:9")).unwrap();

        assert_eq!(downloads.origin, "http://127.0.0.1:9");
        assert_eq!(downloads.port, 9);
    }

    #[test]
    fn public_http_is_rejected() {
        let err = parse_downloads(Some("http://downloads.example")).unwrap_err();

        assert_eq!(err.code(), crate::Code::ConfigInvalidEnv);
    }

    #[test]
    fn a_path_on_the_origin_is_rejected() {
        assert!(parse_downloads(Some("https://downloads.charterapp.dev/mirror")).is_err());
    }

    #[test]
    fn homebrew_paths_are_left_to_brew() {
        assert!(package_manager_owned(Path::new(
            "/opt/homebrew/Caskroom/charter/1.2.0/charter"
        )));
        assert!(package_manager_owned(Path::new(
            "/home/linuxbrew/.linuxbrew/Cellar/charter/1.2.0/bin/charter"
        )));
        assert!(!package_manager_owned(Path::new(
            "/home/user/.local/bin/charter"
        )));
    }

    #[test]
    fn checksum_lines_match_the_archive_name() {
        let sums = "\
abc  other.tar.gz
55da95d839f48874ce8fa4e204a391a1e8dfb354830b6da608d1aadcd2891239  charter.tar.gz
";

        let found = expected_checksum(sums, "charter.tar.gz").unwrap();

        assert_eq!(
            found,
            "55da95d839f48874ce8fa4e204a391a1e8dfb354830b6da608d1aadcd2891239"
        );
    }

    #[test]
    fn a_star_or_dot_slash_prefix_still_matches() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(
            expected_checksum(&format!("{hash} *charter.tar.gz"), "charter.tar.gz").unwrap(),
            hash
        );
        assert_eq!(
            expected_checksum(&format!("{hash} ./charter.tar.gz"), "charter.tar.gz").unwrap(),
            hash
        );
    }

    #[test]
    fn a_missing_checksum_is_an_error() {
        let err = expected_checksum("abcd  other.tar.gz", "charter.tar.gz").unwrap_err();

        assert!(err.to_string().contains("no entry"), "{err}");
    }

    #[test]
    fn the_archive_yields_the_nested_charter_binary() {
        let binary = b"charter-bytes";
        let archive = gzip_archive(&[
            ("charter-1.2.0-target/LICENSE", b"license"),
            ("charter-1.2.0-target/charter", binary),
        ]);

        let found = extract_charter(&archive).unwrap();

        assert_eq!(found, binary);
    }

    #[test]
    fn a_path_that_climbs_out_of_the_archive_is_not_the_binary() {
        assert!(!is_charter_member(Path::new("../charter")));
        assert!(!is_charter_member(Path::new("/charter")));
        assert!(!is_charter_member(Path::new("dir/charter.txt")));
        assert!(is_charter_member(Path::new("charter-1.2.0-target/charter")));
        assert!(is_charter_member(Path::new("./charter")));
    }

    #[test]
    fn replace_executable_writes_an_executable_and_removes_the_temp_file() {
        let dir = std::env::temp_dir().join(format!("charter-upgrade-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("charter");
        std::fs::write(&dest, b"old").unwrap();

        replace_executable(&dest, b"new-binary").unwrap();

        assert_eq!(std::fs::read(&dest).unwrap(), b"new-binary");
        let mode = std::fs::metadata(&dest).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111);
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().contains("upgrade"))
            .collect();
        assert_eq!(leftovers, Vec::<std::ffi::OsString>::new(), "{leftovers:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_newer_manifest_replaces_the_destination() {
        let target = release_target(std::env::consts::OS, std::env::consts::ARCH).unwrap();
        let version = "9.9.9";
        let binary = b"upgraded-charter-binary";
        let archive_name = archive_name(version, target);
        let archive = gzip_archive(&[(&format!("charter-{version}-{target}/charter"), binary)]);
        let hash = sha256_hex(&archive);
        let sums = format!("{hash}  {archive_name}\n");
        let server = TestServer::spawn();
        let manifest = format!(
            r#"{{
                "version": "{version}",
                "tag": "v{version}",
                "base_url": "{}/v{version}/",
                "prerelease": false,
                "assets": {{ "{target}": "{archive_name}" }},
                "checksums": "SHA256SUMS"
            }}"#,
            server.origin
        );
        server.insert("/latest.json", 200, manifest.into_bytes());
        server.insert(&format!("/v{version}/{archive_name}"), 200, archive);
        server.insert(
            &format!("/v{version}/{CHECKSUMS_NAME}"),
            200,
            sums.into_bytes(),
        );

        let downloads = parse_downloads(Some(&server.origin)).unwrap();
        let client = http_client().unwrap();
        let decision = published_release(&client, &downloads, target, "1.0.0").unwrap();
        let dest = server.dir.join("charter");
        std::fs::write(&dest, b"old").unwrap();
        let report = execute(&client, &downloads, &decision, &dest).unwrap();

        assert_eq!(report.status, STATUS_INSTALLED);
        assert_eq!(report.from, "1.0.0");
        assert_eq!(report.to, version);
        assert_eq!(std::fs::read(&dest).unwrap(), binary);
    }

    #[test]
    fn the_same_published_version_does_not_download_the_archive() {
        let target = release_target(std::env::consts::OS, std::env::consts::ARCH).unwrap();
        let server = TestServer::spawn();
        let manifest = format!(
            r#"{{
                "version": "1.2.0",
                "tag": "v1.2.0",
                "base_url": "{}/v1.2.0/",
                "assets": {{ "{target}": "{}" }},
                "checksums": "SHA256SUMS"
            }}"#,
            server.origin,
            archive_name("1.2.0", target)
        );
        server.insert("/latest.json", 200, manifest.into_bytes());
        let downloads = parse_downloads(Some(&server.origin)).unwrap();
        let client = http_client().unwrap();

        let decision = published_release(&client, &downloads, target, "1.2.0").unwrap();

        match decision {
            Decision::Keep { status, .. } => assert_eq!(status, STATUS_UP_TO_DATE),
            Decision::Install { .. } => panic!("expected to stay on 1.2.0"),
        }
    }

    #[test]
    fn a_newer_local_build_is_not_downgraded() {
        let target = release_target(std::env::consts::OS, std::env::consts::ARCH).unwrap();
        let server = TestServer::spawn();
        let manifest = format!(
            r#"{{
                "version": "1.0.0-alpha.1",
                "tag": "v1.0.0-alpha.1",
                "base_url": "{}/v1.0.0-alpha.1/",
                "assets": {{ "{target}": "{}" }},
                "checksums": "SHA256SUMS"
            }}"#,
            server.origin,
            archive_name("1.0.0-alpha.1", target)
        );
        server.insert("/latest.json", 200, manifest.into_bytes());
        let downloads = parse_downloads(Some(&server.origin)).unwrap();
        let decision =
            published_release(&http_client().unwrap(), &downloads, target, "1.0.0").unwrap();

        match decision {
            Decision::Keep {
                status, published, ..
            } => {
                assert_eq!(status, STATUS_AHEAD);
                assert_eq!(published, "1.0.0-alpha.1");
            }
            Decision::Install { .. } => panic!("expected to keep the newer build"),
        }
    }

    #[test]
    fn an_explicit_older_version_is_installed() {
        let target = release_target(std::env::consts::OS, std::env::consts::ARCH).unwrap();
        let version = "0.9.0";
        let binary = b"older-charter";
        let archive_name = archive_name(version, target);
        let archive = gzip_archive(&[("nested/charter", binary)]);
        let hash = sha256_hex(&archive);
        let server = TestServer::spawn();
        server.insert(&format!("/v{version}/{archive_name}"), 200, archive);
        server.insert(
            &format!("/v{version}/{CHECKSUMS_NAME}"),
            200,
            format!("{hash}  {archive_name}\n").into_bytes(),
        );
        let downloads = parse_downloads(Some(&server.origin)).unwrap();
        let decision = explicit_release(&downloads, target, "1.2.0", version).unwrap();
        let dest = server.dir.join("charter");
        std::fs::write(&dest, b"current").unwrap();

        let report = execute(&http_client().unwrap(), &downloads, &decision, &dest).unwrap();

        assert_eq!(report.to, version);
        assert_eq!(std::fs::read(&dest).unwrap(), binary);
        assert!(report_line(&report).contains("was 1.2.0"));
    }

    #[test]
    fn a_bad_checksum_leaves_the_binary_in_place() {
        let target = release_target(std::env::consts::OS, std::env::consts::ARCH).unwrap();
        let version = "2.0.0";
        let archive_name = archive_name(version, target);
        let archive = gzip_archive(&[("nested/charter", b"tampered")]);
        let server = TestServer::spawn();
        server.insert(&format!("/v{version}/{archive_name}"), 200, archive);
        server.insert(
            &format!("/v{version}/{CHECKSUMS_NAME}"),
            200,
            format!(
                "{}  {archive_name}\n",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            )
            .into_bytes(),
        );
        let downloads = parse_downloads(Some(&server.origin)).unwrap();
        let decision = explicit_release(&downloads, target, "1.0.0", version).unwrap();
        let dest = server.dir.join("charter");
        std::fs::write(&dest, b"kept").unwrap();

        let err = execute(&http_client().unwrap(), &downloads, &decision, &dest).unwrap_err();

        assert!(err.to_string().contains("checksum mismatch"), "{err}");
        assert_eq!(std::fs::read(&dest).unwrap(), b"kept");
    }

    #[test]
    fn a_manifest_that_points_off_host_is_refused() {
        let target = release_target(std::env::consts::OS, std::env::consts::ARCH).unwrap();
        let server = TestServer::spawn();
        let archive_name = archive_name("3.0.0", target);
        let manifest = format!(
            r#"{{
                "version": "3.0.0",
                "tag": "v3.0.0",
                "base_url": "https://evil.example/v3.0.0/",
                "assets": {{ "{target}": "{archive_name}" }},
                "checksums": "SHA256SUMS"
            }}"#
        );
        server.insert("/latest.json", 200, manifest.into_bytes());
        let downloads = parse_downloads(Some(&server.origin)).unwrap();

        let err =
            published_release(&http_client().unwrap(), &downloads, target, "1.0.0").unwrap_err();

        assert!(err.to_string().contains("unexpected URL"), "{err}");
    }

    #[test]
    fn an_up_to_date_line_names_the_version() {
        let report = Report {
            status: STATUS_UP_TO_DATE,
            from: "1.2.0".to_owned(),
            to: "1.2.0".to_owned(),
            target: LINUX_X64.to_owned(),
            path: None,
        };

        assert_eq!(report_line(&report), "Charter 1.2.0 is up to date");
    }

    fn gzip_archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut raw = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut raw);
            for (path, bytes) in files {
                let mut header = tar::Header::new_gnu();
                header.set_path(path).unwrap();
                header.set_size(u64::try_from(bytes.len()).unwrap());
                header.set_mode(0o755);
                header.set_cksum();
                builder.append(&header, *bytes).unwrap();
            }
            builder.finish().unwrap();
        }
        let mut encoded = Vec::new();
        {
            let mut gzip =
                flate2::write::GzEncoder::new(&mut encoded, flate2::Compression::default());
            gzip.write_all(&raw).unwrap();
            gzip.finish().unwrap();
        }
        encoded
    }

    type Routes = Arc<std::sync::Mutex<HashMap<String, (u16, Vec<u8>)>>>;

    struct TestServer {
        origin: String,
        dir: PathBuf,
        routes: Routes,
        shutdown: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl TestServer {
        fn spawn() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();
            let routes = Arc::new(std::sync::Mutex::new(HashMap::new()));
            let shutdown = Arc::new(AtomicBool::new(false));
            let routes_thread = Arc::clone(&routes);
            let shutdown_thread = Arc::clone(&shutdown);
            let handle = thread::spawn(move || serve(&listener, &routes_thread, &shutdown_thread));
            let dir = std::env::temp_dir().join(format!("charter-upgrade-http-{port}"));
            drop(std::fs::remove_dir_all(&dir));
            std::fs::create_dir_all(&dir).unwrap();
            Self {
                origin: format!("http://127.0.0.1:{port}"),
                dir,
                routes,
                shutdown,
                handle: Some(handle),
            }
        }

        fn insert(&self, path: &str, status: u16, body: Vec<u8>) {
            self.routes
                .lock()
                .expect("routes")
                .insert(path.to_owned(), (status, body));
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.shutdown.store(true, AtomicOrdering::Relaxed);
            if let Some(handle) = self.handle.take() {
                drop(handle.join());
            }
            drop(std::fs::remove_dir_all(&self.dir));
        }
    }

    fn serve(listener: &TcpListener, routes: &Routes, shutdown: &AtomicBool) {
        while !shutdown.load(AtomicOrdering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    drop(stream.set_read_timeout(Some(Duration::from_secs(2))));
                    let mut buf = Vec::new();
                    let mut tmp = [0_u8; 1024];
                    loop {
                        match stream.read(&mut tmp) {
                            Ok(0) | Err(_) => break,
                            Ok(read) => {
                                buf.extend_from_slice(&tmp[..read]);
                                if buf.windows(4).any(|window| window == b"\r\n\r\n")
                                    || buf.len() > 16_384
                                {
                                    break;
                                }
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&buf);
                    let path = text.split_whitespace().nth(1).unwrap_or("/");
                    let path = path.split('?').next().unwrap_or(path);
                    let (status, body) = routes
                        .lock()
                        .expect("routes")
                        .get(path)
                        .cloned()
                        .unwrap_or_else(|| (404, b"missing".to_vec()));
                    let reason = if status == 200 { "OK" } else { "Not Found" };
                    let header = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    drop(stream.write_all(header.as_bytes()));
                    drop(stream.write_all(&body));
                }
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock
                        || err.kind() == std::io::ErrorKind::Interrupted =>
                {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    }
}
