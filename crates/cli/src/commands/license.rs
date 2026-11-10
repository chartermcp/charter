//! `charter license` — store and refresh a license key. Never creates one.

use std::path::PathBuf;

use chrono::Utc;
use license::PaidFeatures;
use license::Refresh;
use license::Remote;
use license::Verified;
use license::default_license_path;
use license::read_stored;
use license::trusted_keys;
use license::verify;
use license::write_stored;

use crate::output;

const EXAMPLES: &str = "\
Examples:
  charter license set v4.public.example
  charter license refresh";

/// Store or refresh the license key from the account page.
///
/// The key is created on the website after signup and payment. This command
/// checks the signature and stores the key. It does not generate one.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct LicenseArgs {
    #[command(subcommand)]
    command: LicenseCommand,
}

#[derive(clap::Subcommand, Debug)]
enum LicenseCommand {
    /// Check a license key and store it
    Set(SetArgs),
    /// Re-read this license from the license server
    Refresh(RefreshArgs),
}

#[derive(clap::Args, Debug)]
struct SetArgs {
    /// The license key. Omit to use `CHARTER_LICENSE_KEY`.
    token: Option<String>,
}

#[derive(clap::Args, Debug)]
struct RefreshArgs;

impl LicenseArgs {
    pub(crate) fn run(&self) -> crate::Result<()> {
        match &self.command {
            LicenseCommand::Set(args) => args.run(),
            LicenseCommand::Refresh(_) => refresh(),
        }
    }
}

impl SetArgs {
    fn run(&self) -> crate::Result<()> {
        let token = match &self.token {
            Some(token) => token.trim().to_owned(),
            None => std::env::var("CHARTER_LICENSE_KEY").map_err(|_| {
                crate::CliError::new(crate::Code::ConfigMissingEnv, "no license key was given")
                    .with_step("Paste the key: charter license set <key>")
                    .with_step("Or set CHARTER_LICENSE_KEY.")
            })?,
        };
        let keys = load_keys()?;
        let verified = verify(&token, &keys, Utc::now()).map_err(|err| {
            crate::CliError::new(crate::Code::ConfigInvalidFile, err.to_string())
                .with_step("Copy the key again from the account page.")
        })?;
        let path = license_path();
        write_stored(&path, &verified.token)?;
        output::status(format_args!(
            "stored license {} for {} ({})",
            verified.license_id, verified.email, verified.plan
        ))?;
        output::status(format_args!("file: {}", path.display()))?;
        Ok(())
    }
}

fn refresh() -> crate::Result<()> {
    let keys = load_keys()?;
    let path = license_path();
    let Some(token) = current_token()? else {
        return Err(crate::CliError::new(
            crate::Code::ConfigMissingEnv,
            "no license key is stored",
        )
        .with_step("Run charter license set with the key from the account page."));
    };
    let current = verify(&token, &keys, Utc::now())
        .map_err(|err| crate::CliError::new(crate::Code::ConfigInvalidFile, err.to_string()))?;
    let remote = fetch_remote(&current)?;
    match license::decide(&current, remote, &keys, Utc::now()) {
        Refresh::Keep => output::status(format_args!(
            "kept the stored license; the license server was not used"
        )),
        Refresh::Replace(verified) => {
            write_stored(&path, &verified.token)?;
            output::status(format_args!(
                "updated license {} for {}",
                verified.license_id, verified.email
            ))
        }
        Refresh::Clear => {
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
            output::status(format_args!(
                "removed the stored license; paid features stay off"
            ))
        }
    }
}

/// Paid-feature switches for this process.
///
/// A missing or bad key is the free tier. The process keeps running.
#[allow(clippy::fn_params_excessive_bools)]
pub(crate) fn paid_features(
    no_console: bool,
    no_organizations: bool,
    no_invitations: bool,
    no_sso: bool,
) -> crate::Result<PaidFeatures> {
    let verified = match active() {
        Active::None => None,
        Active::Invalid(message) => {
            output::warn(format_args!(
                "license key was not accepted ({message}); paid features stay off"
            ))?;
            None
        }
        Active::Valid(verified) => Some(verified),
    };
    Ok(PaidFeatures::resolve(
        verified.as_ref(),
        no_console,
        no_organizations,
        no_invitations,
        no_sso,
    ))
}

enum Active {
    None,
    Invalid(String),
    Valid(Verified),
}

fn active() -> Active {
    let keys = match load_keys() {
        Ok(keys) => keys,
        Err(err) => return Active::Invalid(err.summary().to_owned()),
    };
    let token = match current_token() {
        Ok(Some(token)) => token,
        Ok(None) => return Active::None,
        Err(err) => return Active::Invalid(err.summary().to_owned()),
    };
    match verify(&token, &keys, Utc::now()) {
        Ok(verified) => Active::Valid(verified),
        Err(err) => Active::Invalid(err.to_string()),
    }
}

fn current_token() -> crate::Result<Option<String>> {
    if let Ok(token) = std::env::var("CHARTER_LICENSE_KEY") {
        let token = token.trim().to_owned();
        if !token.is_empty() {
            return Ok(Some(token));
        }
    }
    read_stored(&license_path()).map_err(|err| {
        crate::CliError::new(
            crate::Code::FileUnreadable,
            "could not read the license file",
        )
        .with_detail(err.to_string())
    })
}

fn license_path() -> PathBuf {
    default_license_path()
}

fn load_keys() -> crate::Result<Vec<license::TrustedKey>> {
    let extra = std::env::var("CHARTER_LICENSE_TRUSTED_KEYS").ok();
    trusted_keys(extra.as_deref()).map_err(|err| {
        crate::CliError::new(crate::Code::ConfigInvalidEnv, err.to_string())
            .with_step("Set CHARTER_LICENSE_TRUSTED_KEYS to kid:base64 pairs, separated by commas.")
    })
}

fn fetch_remote(current: &Verified) -> crate::Result<Remote> {
    let Ok(base) = std::env::var("CHARTER_LICENSE_URL") else {
        return Err(crate::CliError::new(
            crate::Code::ConfigMissingEnv,
            "CHARTER_LICENSE_URL is not set",
        )
        .with_step(
            "Set CHARTER_LICENSE_URL to the license server, for example https://license.example.",
        ));
    };
    let url = format!(
        "{}/v1/licenses?license_id__eq={}&_limit=1",
        base.trim_end_matches('/'),
        current.license_id
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|err| {
            crate::CliError::new(
                crate::Code::RuntimeInternal,
                "could not build an HTTP client",
            )
            .with_detail(err.to_string())
        })?;
    let mut request = client.get(url);
    if let Ok(key) = std::env::var("CHARTER_LICENSE_API_KEY") {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let Ok(response) = request.send() else {
        return Ok(Remote::Unreachable);
    };
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Remote::Gone);
    }
    if !response.status().is_success() {
        return Ok(Remote::Unreachable);
    }
    let body: serde_json::Value = match response.json() {
        Ok(body) => body,
        Err(_) => return Ok(Remote::Unreachable),
    };
    let token = body
        .get("data")
        .and_then(|data| data.as_array())
        .and_then(|rows| rows.first())
        .and_then(|row| row.get("attributes"))
        .and_then(|attributes| attributes.get("token"))
        .and_then(|token| token.as_str())
        .map(str::to_owned);
    token.map_or(Ok(Remote::Unreachable), |token| Ok(Remote::Token(token)))
}
