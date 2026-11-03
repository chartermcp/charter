//! Resolve and ensure the local Postgres used by `charter dev`.

use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::settings::{
    is_loopback_postgres_url, local_compose_database_url, mcp_server_name, optional_database_url,
};
use crate::{Result, output};

const COMPOSE_FILE: &str = "compose.yaml";
const WAIT_TIMEOUT: Duration = Duration::from_secs(60);
const WAIT_POLL: Duration = Duration::from_millis(500);
/// Consecutive `pg_isready` successes required before proceeding. Postgres
/// Alpine often accepts queries briefly, then restarts after initdb — a single
/// ready check races that restart and loses the follow-on migrate/seed.
const READY_STREAK: u32 = 3;

/// How the URL for this `dev` run was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatabaseUrlSource {
    /// Explicit non-empty `DATABASE_URL`.
    Env,
    /// Derived Compose URL because `DATABASE_URL` was unset.
    Derived,
}

/// URL plus whether it came from the environment or was derived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedDatabaseUrl {
    pub url: String,
    pub source: DatabaseUrlSource,
}

/// Resolve `DATABASE_URL`, or derive the Compose Postgres URL from the project slug.
pub(crate) fn resolve_database_url() -> Result<ResolvedDatabaseUrl> {
    resolve_database_url_from(optional_database_url, mcp_server_name)
}

fn resolve_database_url_from(
    optional_url: impl FnOnce() -> Result<Option<String>>,
    slug: impl FnOnce() -> String,
) -> Result<ResolvedDatabaseUrl> {
    Ok(optional_url()?.map_or_else(
        || ResolvedDatabaseUrl {
            url: local_compose_database_url(&slug()),
            source: DatabaseUrlSource::Derived,
        },
        |url| ResolvedDatabaseUrl {
            url,
            source: DatabaseUrlSource::Env,
        },
    ))
}

/// Ensure local Compose Postgres is up when `dev` needs it.
///
/// Runs when the URL was derived, or when an explicit loopback URL fails a
/// quick TCP probe. Requires `./compose.yaml` and Docker on `PATH`. Waits for
/// `pg_isready` inside the container (the same check as the Compose healthcheck),
/// not merely for the published port to accept TCP.
pub(crate) fn ensure_local_postgres(url: &str, source: DatabaseUrlSource) -> Result<()> {
    let needs_compose = source == DatabaseUrlSource::Derived
        || (is_loopback_postgres_url(url) && !postgres_port_open(url));
    if !needs_compose {
        return Ok(());
    }
    if !is_loopback_postgres_url(url) {
        return Ok(());
    }

    if !Path::new(COMPOSE_FILE).is_file() {
        return Err(crate::CliError::new(
            crate::Code::ConfigMissingEnv,
            format!("no `{COMPOSE_FILE}` in the current directory"),
        )
        .with_step("Run `charter setup` to write compose.yaml and a matching DATABASE_URL.")
        .with_step("Or export DATABASE_URL to a reachable Postgres."));
    }

    output::status(format_args!(
        "Starting Compose Postgres (`docker compose up -d postgres`)…"
    ))?;

    let status = Command::new("docker")
        .args(["compose", "up", "-d", "postgres"])
        .status()
        .map_err(|err| {
            crate::CliError::new(
                crate::Code::RuntimeInternal,
                format!("could not run `docker compose`: {err}"),
            )
            .with_step("Install Docker so `charter dev` can start Compose Postgres.")
            .with_step("Or start Postgres yourself and set DATABASE_URL.")
        })?;

    if !status.success() {
        return Err(crate::CliError::new(
            crate::Code::RuntimeInternal,
            format!("`docker compose up -d postgres` exited with {status}"),
        )
        .with_step("Check compose.yaml and that port 5432 is free.")
        .with_step("Install Docker if it is missing, or set DATABASE_URL to a running Postgres."));
    }

    wait_for_postgres_ready(url)
}

fn postgres_port_open(url: &str) -> bool {
    let Some(addr) = postgres_tcp_addr(url) else {
        return false;
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

fn wait_for_postgres_ready(url: &str) -> Result<()> {
    let (user, database) = postgres_user_and_database(url).unwrap_or_else(|| {
        let slug = mcp_server_name();
        (slug.clone(), slug)
    });
    let deadline = Instant::now() + WAIT_TIMEOUT;
    let mut streak = 0_u32;
    while Instant::now() < deadline {
        if pg_isready(&user, &database) {
            streak += 1;
            if streak >= READY_STREAK {
                output::status(format_args!(
                    "Postgres is ready (`pg_isready -U {user} -d {database}`)"
                ))?;
                return Ok(());
            }
        } else {
            streak = 0;
        }
        thread::sleep(WAIT_POLL);
    }
    Err(crate::CliError::new(
        crate::Code::DbConnectFailed,
        format!("timed out waiting for Postgres (`pg_isready -U {user} -d {database}`)"),
    )
    .with_step("Check `docker compose ps` and the postgres service logs.")
    .with_step("Or set DATABASE_URL to a Postgres that is already running."))
}

fn pg_isready(user: &str, database: &str) -> bool {
    Command::new("docker")
        .args([
            "compose",
            "exec",
            "-T",
            "postgres",
            "pg_isready",
            "-U",
            user,
            "-d",
            database,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// `(user, database)` from a `postgres://user:pass@host/db` URL.
fn postgres_user_and_database(url: &str) -> Option<(String, String)> {
    let rest = url.split_once("://")?.1;
    let rest = rest.split_once(['?', '#']).map_or(rest, |(head, _)| head);
    let (authority, database) = rest.split_once('/')?;
    if database.is_empty() {
        return None;
    }
    let userinfo = authority.split_once('@')?.0;
    let user = userinfo.split_once(':').map_or(userinfo, |(user, _)| user);
    if user.is_empty() {
        return None;
    }
    Some((user.to_owned(), database.to_owned()))
}

fn postgres_tcp_addr(url: &str) -> Option<std::net::SocketAddr> {
    let rest = url.split_once("://")?.1;
    let rest = rest.split_once(['?', '#']).map_or(rest, |(head, _)| head);
    let authority = rest
        .split_once('/')
        .map_or(rest, |(authority, _)| authority);
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = if let Some(stripped) = host_port.strip_prefix('[') {
        let (host, rest) = stripped.split_once(']')?;
        let port = rest
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(5432);
        (host, port)
    } else if let Some((host, port)) = host_port.rsplit_once(':') {
        (host, port.parse().unwrap_or(5432))
    } else {
        (host_port, 5432)
    };
    let host = if host.is_empty() { "127.0.0.1" } else { host };
    let host = match host {
        "localhost" => "127.0.0.1",
        other => other,
    };
    format!("{host}:{port}").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_compose_url_when_database_url_is_unset() {
        let resolved = resolve_database_url_from(|| Ok(None), || "acme_api".to_owned()).unwrap();
        assert_eq!(resolved.source, DatabaseUrlSource::Derived);
        assert_eq!(
            resolved.url,
            "postgres://acme_api:acme_api@localhost:5432/acme_api"
        );
    }

    #[test]
    fn keeps_explicit_database_url() {
        let resolved = resolve_database_url_from(
            || Ok(Some("postgres://u:p@db.internal/db".to_owned())),
            || "unused".to_owned(),
        )
        .unwrap();
        assert_eq!(resolved.source, DatabaseUrlSource::Env);
        assert_eq!(resolved.url, "postgres://u:p@db.internal/db");
    }

    #[test]
    fn postgres_tcp_addr_parses_loopback_urls() {
        assert_eq!(
            postgres_tcp_addr("postgres://charter:charter@localhost:5432/charter")
                .unwrap()
                .to_string(),
            "127.0.0.1:5432"
        );
        assert_eq!(
            postgres_tcp_addr("postgres://u:p@127.0.0.1:5433/db")
                .unwrap()
                .to_string(),
            "127.0.0.1:5433"
        );
    }

    #[test]
    fn postgres_user_and_database_reads_compose_style_urls() {
        assert_eq!(
            postgres_user_and_database(
                "postgres://dublin_rentals:dublin_rentals@localhost:5432/dublin_rentals"
            ),
            Some(("dublin_rentals".to_owned(), "dublin_rentals".to_owned()))
        );
    }
}
