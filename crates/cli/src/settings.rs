//! Settings read straight from the environment rather than through clap.
//!
//! These skip clap's `env = ...` fallback (see [`crate::flags`]) because a
//! connection URL carries credentials, which should never land in shell
//! history or `ps`.

/// Default MCP server name when `CHARTER_API_NAME` is unset or empty.
pub(crate) const DEFAULT_MCP_SERVER_NAME: &str = "charter";

/// `lookup` is taken explicitly rather than read from the environment
/// directly, so tests can drive it without mutating process globals.
fn required(
    key: &str,
    lookup: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> crate::Result<String> {
    lookup(key).map_err(|_| {
        crate::CliError::new(crate::Code::ConfigMissingEnv, format!("{key} is not set")).with_step(
            format!("Add `{key}=...` to .env, or export it in your shell."),
        )
    })
}

/// The database connection URL that every database-backed subcommand needs.
///
/// Accepts `postgres://…` / `postgresql://…`. An unset or empty
/// `DATABASE_URL` is an error — run `charter setup` or set the URL explicitly.
///
/// # Errors
///
/// Returns an error when `DATABASE_URL` is unset, empty, or non-Unicode.
pub(crate) fn database_url() -> crate::Result<String> {
    database_url_from(|key| std::env::var(key))
}

/// Resolve `DATABASE_URL` from `lookup`. Injected so tests can drive it without
/// mutating process globals.
fn database_url_from(
    lookup: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> crate::Result<String> {
    match lookup("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => Ok(url),
        Ok(_) | Err(std::env::VarError::NotPresent) => Err(crate::CliError::new(
            crate::Code::ConfigMissingEnv,
            "DATABASE_URL is not set".to_owned(),
        )
        .with_step("Run `charter setup` to write a local `.env` and `compose.yaml`.")
        .with_step("Or export `DATABASE_URL=postgres://user:pass@host:5432/db`.")
        .with_step("For local Compose Postgres: `docker compose up -d postgres`.")),
        Err(std::env::VarError::NotUnicode(_)) => required("DATABASE_URL", lookup),
    }
}

/// `DATABASE_URL` when set and non-empty; `None` when unset or blank.
///
/// Used by `charter dev`, which can derive a Compose URL when the env is
/// missing. Other commands use [`database_url`].
pub(crate) fn optional_database_url() -> crate::Result<Option<String>> {
    optional_database_url_from(|key| std::env::var(key))
}

fn optional_database_url_from(
    lookup: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> crate::Result<Option<String>> {
    match lookup("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => Ok(Some(url)),
        Ok(_) | Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => required("DATABASE_URL", lookup).map(Some),
    }
}

/// Compose-style local Postgres URL for `slug` (`postgres://slug:slug@localhost:5432/slug`).
#[must_use]
pub(crate) fn local_compose_database_url(slug: &str) -> String {
    format!("postgres://{slug}:{slug}@localhost:5432/{slug}")
}

/// An API / project display name reduced to an identifier usable as an MCP
/// server name (and Compose Postgres role): lowercase, separators become `_`,
/// never empty, never leading with a digit.
pub(crate) fn slug_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_');
    match out.chars().next() {
        None => DEFAULT_MCP_SERVER_NAME.to_owned(),
        Some(first) if first.is_ascii_digit() => format!("_{out}"),
        Some(_) => out.to_owned(),
    }
}

/// MCP registration name from `CHARTER_API_NAME`, or [`DEFAULT_MCP_SERVER_NAME`].
pub(crate) fn mcp_server_name() -> String {
    mcp_server_name_from(|key| std::env::var(key))
}

fn mcp_server_name_from(lookup: impl Fn(&str) -> Result<String, std::env::VarError>) -> String {
    match lookup("CHARTER_API_NAME") {
        Ok(name) if !name.trim().is_empty() => slug_name(&name),
        _ => DEFAULT_MCP_SERVER_NAME.to_owned(),
    }
}

/// Read an optional numeric setting from the environment.
///
/// An unset variable is `None`, but a malformed one is an error rather than
/// a silent fallback to the default. `lookup` is taken explicitly rather than
/// read from the environment directly, so tests can drive it without
/// mutating process globals.
///
/// # Errors
///
/// Returns [`std::io::ErrorKind::InvalidInput`] when the variable is set to
/// something that doesn't parse as `T`.
pub(crate) fn env_number<T: std::str::FromStr>(
    key: &str,
    lookup: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> crate::Result<Option<T>> {
    let Ok(raw) = lookup(key) else {
        return Ok(None);
    };

    raw.trim().parse().map(Some).map_err(|_| {
        crate::CliError::new(
            crate::Code::ConfigInvalidEnv,
            format!("{key}: expected a number, got `{raw}`"),
        )
        .with_step(format!(
            "Set {key} to a whole number, or unset it to use the default."
        ))
    })
}

const DEFAULT_PG_PORT: u16 = 5432;

/// A short label for a connection URL (host/db).
///
/// Hand-parsed rather than using driver options, so the label reflects the
/// URL given rather than filled-in defaults; userinfo is dropped so a
/// password in `DATABASE_URL` never reaches the terminal.
pub(crate) fn connection_label(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split_once(['?', '#']).map_or(rest, |(head, _)| head);
    let (authority, database) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = split_host_port(authority.rsplit_once('@').map_or(authority, |(_, h)| h));

    let host = if host.is_empty() { "localhost" } else { host };
    let database = if database.is_empty() {
        "postgres"
    } else {
        database
    };

    match port {
        Some(port) if port != DEFAULT_PG_PORT => format!("{host}:{port}/{database}"),
        _ => format!("{host}/{database}"),
    }
}

/// Split `host[:port]`, keeping the bracketed IPv6 form intact.
fn split_host_port(value: &str) -> (&str, Option<u16>) {
    // In `[::1]:5432` only the colon after the closing bracket is a separator.
    let separator = if value.starts_with('[') {
        value.find("]:").map(|i| i + 1)
    } else {
        value.rfind(':')
    };

    let Some(separator) = separator else {
        return (value, None);
    };

    // `find`/`rfind` return char boundaries, so this can't split mid-character.
    let (host, port) = value.split_at(separator);
    port.strip_prefix(':')
        .and_then(|port| port.parse().ok())
        .map_or((value, None), |port| (host, Some(port)))
}

/// True when `url` targets loopback Postgres (Compose-friendly auto-start).
#[must_use]
pub(crate) fn is_loopback_postgres_url(url: &str) -> bool {
    let Ok(()) = kernel::require_postgres_url(url) else {
        return false;
    };
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split_once(['?', '#']).map_or(rest, |(head, _)| head);
    let authority = rest
        .split_once('/')
        .map_or(rest, |(authority, _)| authority);
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, _) = split_host_port(host);
    let host = host.trim_matches(|c| c == '[' || c == ']');
    matches!(host, "" | "localhost" | "127.0.0.1" | "::1")
}

/// The failure every database-backed command shares, named so the operator
/// knows which server was tried without `DATABASE_URL`'s password leaking
/// into the terminal.
pub(crate) fn connect_failed(url: &str, err: impl std::fmt::Display) -> crate::CliError {
    connect_failed_with_detail(url, err.to_string())
        .with_step("Run `charter health` to test the connection on its own.")
}

/// [`connect_failed`] without the step pointing at `charter health`, for
/// `charter health` itself.
pub(crate) fn connect_failed_with_detail(url: &str, detail: impl Into<String>) -> crate::CliError {
    crate::CliError::new(
        crate::Code::DbConnectFailed,
        format!("could not reach the database at {}", connection_label(url)),
    )
    .with_detail(detail)
    .with_step("Check the database is running and accepting connections.")
    .with_step("Check DATABASE_URL names the right host, port and database.")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Each test injects its own `lookup` closure instead of touching the
    // process environment, so nothing races with a sibling test in the same
    // binary.

    fn absent(_: &str) -> Result<String, std::env::VarError> {
        Err(std::env::VarError::NotPresent)
    }

    #[test]
    fn a_missing_variable_is_reported_with_its_name() {
        let err = required("CHARTER_TEST_SETTINGS_ABSENT", absent).unwrap_err();

        assert_eq!(err.code(), crate::Code::ConfigMissingEnv);
        assert!(
            err.to_string().contains("CHARTER_TEST_SETTINGS_ABSENT"),
            "{err}"
        );
        assert!(err.next_steps()[0].contains(".env"), "{err}");
    }

    #[test]
    fn a_present_variable_is_returned() {
        let value = required("CHARTER_TEST_SETTINGS_PRESENT", |_| {
            Ok("postgres://localhost/db".to_owned())
        })
        .unwrap();

        assert_eq!(value, "postgres://localhost/db");
    }

    #[test]
    fn database_url_errors_when_unset() {
        let err = database_url_from(absent).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigMissingEnv);
        assert!(err.to_string().contains("DATABASE_URL"), "{err}");
    }

    #[test]
    fn database_url_errors_when_empty() {
        let err = database_url_from(|_| Ok(String::new())).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigMissingEnv);
    }

    #[test]
    fn database_url_errors_when_whitespace_only() {
        let err = database_url_from(|_| Ok("   ".to_owned())).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigMissingEnv);
    }

    #[test]
    fn database_url_keeps_an_explicit_value() {
        let url = database_url_from(|_| Ok("postgres://localhost/db".to_owned())).unwrap();

        assert_eq!(url, "postgres://localhost/db");
    }

    #[test]
    fn optional_database_url_is_none_when_unset() {
        assert_eq!(optional_database_url_from(absent).unwrap(), None);
    }

    #[test]
    fn local_compose_database_url_matches_setup_template() {
        assert_eq!(
            local_compose_database_url("dublin_rentals"),
            "postgres://dublin_rentals:dublin_rentals@localhost:5432/dublin_rentals"
        );
    }

    #[test]
    fn loopback_postgres_urls_are_detected() {
        assert!(is_loopback_postgres_url(
            "postgres://charter:charter@localhost:5432/charter"
        ));
        assert!(is_loopback_postgres_url(
            "postgresql://u:p@127.0.0.1:5432/db"
        ));
        assert!(!is_loopback_postgres_url(
            "postgres://u:p@db.internal:5432/db"
        ));
        assert!(!is_loopback_postgres_url("sqlite:./charter.db"));
    }

    #[test]
    fn an_unset_variable_is_none() {
        assert_eq!(
            env_number::<u32>("CHARTER_TEST_SERVE_UNSET", absent).unwrap(),
            None
        );
    }

    #[test]
    fn a_malformed_value_is_rejected() {
        let err =
            env_number::<u32>("CHARTER_TEST_SERVE_BAD", |_| Ok("twelve".to_owned())).unwrap_err();

        assert_eq!(err.code(), crate::Code::ConfigInvalidEnv);
        assert!(err.to_string().contains("expected a number"), "{err}");
    }

    #[test]
    fn surrounding_whitespace_is_tolerated() {
        let value =
            env_number::<u32>("CHARTER_TEST_SERVE_PADDED", |_| Ok(" 32 ".to_owned())).unwrap();

        assert_eq!(value, Some(32));
    }

    #[test]
    fn connection_label_drops_credentials() {
        assert_eq!(
            connection_label("postgres://admin:s3cret@db.internal:5432/charter"),
            "db.internal/charter"
        );
        assert_eq!(
            connection_label("postgres://admin:s3cret@db.internal/charter?sslmode=require"),
            "db.internal/charter"
        );
    }

    #[test]
    fn connection_label_shows_only_a_non_default_port() {
        assert_eq!(
            connection_label("postgres://localhost:5432/charter"),
            "localhost/charter"
        );
        assert_eq!(
            connection_label("postgres://localhost:5433/charter"),
            "localhost:5433/charter"
        );
        assert_eq!(
            connection_label("postgres://user@[::1]:5433/charter"),
            "[::1]:5433/charter"
        );
        assert_eq!(
            connection_label("postgres://[::1]/charter"),
            "[::1]/charter"
        );
    }

    #[test]
    fn connection_label_fills_in_the_implicit_parts() {
        assert_eq!(connection_label("postgres:///charter"), "localhost/charter");
        assert_eq!(
            connection_label("postgres://localhost"),
            "localhost/postgres"
        );
        assert_eq!(connection_label("nonsense"), "nonsense/postgres");
    }

    #[test]
    fn slug_name_lowercases_and_replaces_separators() {
        assert_eq!(slug_name("Dublin Rentals"), "dublin_rentals");
        assert_eq!(slug_name("My API — v2!"), "my_api_v2");
        assert_eq!(slug_name("  spaced  out  "), "spaced_out");
    }

    #[test]
    fn slug_name_never_starts_with_a_digit() {
        assert_eq!(slug_name("2026 Rentals"), "_2026_rentals");
    }

    #[test]
    fn slug_name_falls_back_when_nothing_usable_remains() {
        assert_eq!(slug_name("!!!"), DEFAULT_MCP_SERVER_NAME);
    }

    #[test]
    fn mcp_server_name_defaults_when_unset() {
        assert_eq!(mcp_server_name_from(absent), DEFAULT_MCP_SERVER_NAME);
    }

    #[test]
    fn mcp_server_name_defaults_when_empty() {
        assert_eq!(
            mcp_server_name_from(|_| Ok(String::new())),
            DEFAULT_MCP_SERVER_NAME
        );
    }

    #[test]
    fn mcp_server_name_slugs_the_api_name() {
        assert_eq!(
            mcp_server_name_from(|_| Ok("Dublin Rentals".to_owned())),
            "dublin_rentals"
        );
    }
}
