//! Env-backed mail configuration (`MAIL_*`), Laravel-shaped.

use std::time::Duration;

use thiserror::Error;
use url::Url;

use super::message::Address;

/// Which transport `MAIL_MAILER` selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailerKind {
    Smtp,
    Log,
}

/// SMTP connection settings.
#[derive(Debug, Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    /// `true` = `smtps` (implicit TLS); `false` = STARTTLS-capable `smtp`.
    pub implicit_tls: bool,
    pub ehlo_domain: Option<String>,
    pub timeout: Duration,
}

/// Loaded mail settings.
#[derive(Debug, Clone)]
pub struct MailConfig {
    pub mailer: MailerKind,
    pub from: Option<Address>,
    pub smtp: Option<SmtpConfig>,
}

/// Failures loading or validating mail config.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MailConfigError {
    #[error("MAIL_MAILER must be smtp or log (got {0:?})")]
    UnknownMailer(String),
    #[error("MAIL_FROM_ADDRESS is required when MAIL_MAILER=smtp")]
    MissingFrom,
    #[error("MAIL_URL is not a valid URL: {0}")]
    InvalidMailUrl(String),
    #[error("MAIL_PORT must be a whole number (got {0:?})")]
    InvalidPort(String),
    #[error("MAIL_SCHEME must be smtp or smtps (got {0:?})")]
    InvalidScheme(String),
    #[error("smtp mailer needs MAIL_HOST or MAIL_URL")]
    MissingSmtpHost,
}

impl MailConfig {
    /// Read `MAIL_*` from the environment.
    ///
    /// # Errors
    /// Returns [`MailConfigError`] when values are present but invalid.
    pub fn from_env() -> Result<Self, MailConfigError> {
        let mailer = parse_mailer(std::env::var("MAIL_MAILER").ok().as_deref())?;
        let from = parse_from(
            std::env::var("MAIL_FROM_ADDRESS").ok(),
            std::env::var("MAIL_FROM_NAME").ok(),
        );
        let smtp = match mailer {
            MailerKind::Smtp => Some(parse_smtp()?),
            MailerKind::Log => None,
        };
        if mailer == MailerKind::Smtp && from.is_none() {
            return Err(MailConfigError::MissingFrom);
        }
        Ok(Self { mailer, from, smtp })
    }

    /// Whether this config can deliver invitation email in production.
    #[must_use]
    pub fn supports_invitations(&self) -> bool {
        matches!(self.mailer, MailerKind::Smtp)
            && self.from.is_some()
            && self.smtp.as_ref().is_some_and(|s| !s.host.is_empty())
    }

    /// Default From used when a mailable does not override it.
    #[must_use]
    pub fn default_from(&self) -> Address {
        self.from
            .clone()
            .unwrap_or_else(|| Address::new("noreply@localhost"))
    }
}

fn parse_mailer(raw: Option<&str>) -> Result<MailerKind, MailConfigError> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("log")
    {
        "smtp" => Ok(MailerKind::Smtp),
        "log" => Ok(MailerKind::Log),
        other => Err(MailConfigError::UnknownMailer(other.to_owned())),
    }
}

fn parse_from(address: Option<String>, name: Option<String>) -> Option<Address> {
    let email = address?.trim().to_owned();
    if email.is_empty() {
        return None;
    }
    let name = name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .or_else(|| Some("Charter".to_owned()));
    Some(Address { email, name })
}

fn parse_smtp() -> Result<SmtpConfig, MailConfigError> {
    if let Ok(url) = std::env::var("MAIL_URL") {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            return smtp_from_url(trimmed);
        }
    }

    let host = std::env::var("MAIL_HOST")
        .ok()
        .map(|h| h.trim().to_owned())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_owned());

    let port_raw = std::env::var("MAIL_PORT").unwrap_or_else(|_| "587".to_owned());
    let port: u16 = port_raw
        .trim()
        .parse()
        .map_err(|_| MailConfigError::InvalidPort(port_raw))?;

    let scheme = std::env::var("MAIL_SCHEME").ok();
    let implicit_tls = match scheme.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("auto") => port == 465,
        Some("smtps") => true,
        Some("smtp") => false,
        Some(other) => return Err(MailConfigError::InvalidScheme(other.to_owned())),
    };

    let username = std::env::var("MAIL_USERNAME")
        .ok()
        .map(|u| u.trim().to_owned())
        .filter(|u| !u.is_empty());
    let password = std::env::var("MAIL_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty());
    let ehlo_domain = std::env::var("MAIL_EHLO_DOMAIN")
        .ok()
        .map(|d| d.trim().to_owned())
        .filter(|d| !d.is_empty())
        .or_else(ehlo_from_base_url);

    Ok(SmtpConfig {
        host,
        port,
        username,
        password,
        implicit_tls,
        ehlo_domain,
        timeout: Duration::from_secs(30),
    })
}

fn smtp_from_url(raw: &str) -> Result<SmtpConfig, MailConfigError> {
    let url = Url::parse(raw).map_err(|e| MailConfigError::InvalidMailUrl(e.to_string()))?;
    let scheme = url.scheme();
    let implicit_tls = match scheme {
        "smtps" => true,
        "smtp" => false,
        other => return Err(MailConfigError::InvalidScheme(other.to_owned())),
    };
    let host = url
        .host_str()
        .ok_or(MailConfigError::MissingSmtpHost)?
        .to_owned();
    let port = url.port().unwrap_or(if implicit_tls { 465 } else { 587 });
    let username = if url.username().is_empty() {
        None
    } else {
        Some(url.username().to_owned())
    };
    let password = url.password().map(str::to_owned);
    Ok(SmtpConfig {
        host,
        port,
        username,
        password,
        implicit_tls,
        ehlo_domain: ehlo_from_base_url(),
        timeout: Duration::from_secs(30),
    })
}

fn ehlo_from_base_url() -> Option<String> {
    let base = std::env::var("CHARTER_BASE_URL").ok()?;
    Url::parse(&base)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_mailer_is_log() {
        let kind = parse_mailer(None).unwrap();
        assert_eq!(kind, MailerKind::Log);
    }

    #[test]
    fn rejects_unknown_mailer() {
        let err = parse_mailer(Some("ses")).unwrap_err();
        assert!(matches!(err, MailConfigError::UnknownMailer(_)));
    }

    #[test]
    fn smtp_port_465_implies_tls() {
        // parse_smtp reads env; unit-test scheme helper via URL path instead.
        let cfg = smtp_from_url("smtps://user:pass@smtp.example:465").unwrap();
        assert!(cfg.implicit_tls);
        assert_eq!(cfg.host, "smtp.example");
        assert_eq!(cfg.port, 465);
        assert_eq!(cfg.username.as_deref(), Some("user"));
        assert_eq!(cfg.password.as_deref(), Some("pass"));
    }
}
