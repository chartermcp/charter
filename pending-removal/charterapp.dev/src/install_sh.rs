//! `GET /install.sh` for `curl | sh`. The script text lives in `install.sh.in`.

use topcoat::{Result, context::Cx, router::route};

const TEMPLATE: &str = include_str!("install.sh.in");
const PLACEHOLDER: &str = "__CHARTER_DOWNLOADS_BASE_URL__";

/// CDN origin baked into `/install.sh` when `DOWNLOADS_BASE_URL` is unset.
pub const DEFAULT_DOWNLOADS_BASE_URL: &str = "https://downloads.charterapp.dev";

/// Accepts an `https` origin with no path, so substitution cannot break the shell.
pub fn normalize_base_url(raw: &str) -> std::result::Result<&str, &'static str> {
    let trimmed = raw.trim();
    let (scheme, host) = trimmed.split_once("://").ok_or("need an https origin")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return Err("need an https origin");
    }
    if host.is_empty()
        || host.contains('/')
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
    {
        return Err("need a single https host");
    }
    Ok(trimmed)
}

pub fn script_for_base(base: &str) -> std::result::Result<String, &'static str> {
    let base = normalize_base_url(base)?;
    let script = TEMPLATE.replace(PLACEHOLDER, base);
    if script.contains(PLACEHOLDER) {
        return Err("install.sh template still has a placeholder");
    }
    Ok(script)
}

fn stderr_line(line: impl std::fmt::Display) {
    use std::io::Write;
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{line}");
}

fn script_from_env() -> String {
    if let Ok(configured) = std::env::var("DOWNLOADS_BASE_URL") {
        let configured = configured.trim();
        if !configured.is_empty() {
            match script_for_base(configured) {
                Ok(script) => return script,
                Err(err) => {
                    stderr_line(format!(
                        "charter-site: ignoring invalid DOWNLOADS_BASE_URL ({err})"
                    ));
                }
            }
        }
    }
    match script_for_base(DEFAULT_DOWNLOADS_BASE_URL) {
        Ok(script) => script,
        Err(err) => {
            stderr_line(format!("charter-site: {err}"));
            std::process::exit(1);
        }
    }
}

#[route(GET "/install.sh")]
async fn install_sh(cx: &Cx) -> Result<([(&'static str, &'static str); 2], String)> {
    let _ = cx;
    Ok((
        [
            ("content-type", "text/plain; charset=utf-8"),
            ("cache-control", "public, max-age=300"),
        ],
        script_from_env(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_downloads_origin() {
        assert_eq!(
            normalize_base_url("  https://downloads.charterapp.dev  ").unwrap(),
            "https://downloads.charterapp.dev"
        );
    }

    #[test]
    fn rejects_a_base_url_with_a_path_or_shell() {
        assert!(normalize_base_url("https://downloads.charterapp.dev/charterdl").is_err());
        assert!(normalize_base_url("https://downloads.charterapp.dev/$(id)").is_err());
        assert!(normalize_base_url("http://downloads.charterapp.dev").is_err());
    }

    #[test]
    fn script_replaces_every_placeholder() {
        let script = script_for_base("https://downloads.example").unwrap();
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(!script.contains(PLACEHOLDER));
        assert!(script.contains("BASE_URL=\"${CHARTER_BASE_URL:-https://downloads.example}\""));
        assert!(script.contains("curl -fsSL https://charterapp.dev/install.sh | sh"));
    }
}
