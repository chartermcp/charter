//! Templates for `charter setup`: the compose services and the `.env`
//! settings, rendered per project.

/// Trailing `volumes:` block, appended after the services.
const COMPOSE_VOLUMES: &str = r"
volumes:
  postgres_data:
  grafana-data:
  prometheus-data:
  loki-data:
";

/// Render `compose.yaml`: a postgres service and a Grafana/OTel stack.
pub(super) fn render_compose(slug: &str) -> String {
    let mut compose = format!(
        r#"services:
  postgres:
    image: postgres:17-alpine
    environment:
      POSTGRES_USER: {slug}
      POSTGRES_PASSWORD: {slug}
      POSTGRES_DB: {slug}
    ports:
      - "5432:5432"
    volumes:
      - postgres_data:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U {slug} -d {slug}"]
      interval: 5s
      timeout: 5s
      retries: 10

  lgtm:
    image: grafana/otel-lgtm:0.30.0
    ports:
      - "4000:3000" # Grafana UI
      - "4317:4317" # OTLP gRPC
      - "4318:4318" # OTLP HTTP
      - "9090:9090" # Prometheus API
      - "3200:3200" # Tempo API
    environment:
      - GF_PATHS_DATA=/data/grafana
    volumes:
      - grafana-data:/data/grafana
      - prometheus-data:/data/prometheus
      - loki-data:/data/loki
"#
    );

    compose.push_str(COMPOSE_VOLUMES);
    compose
}

/// Render `.env`: the environment, secrets, Compose Postgres URL, display name,
/// and observability settings. The signing key is generated per project, so no
/// two `charter setup` runs share one. `database_url` must match the Postgres
/// service in `compose.yaml`; `charter dev` starts that service when needed.
pub(super) fn render_env(name: &str, database_url: &str) -> String {
    let cookie_signing_key = server::generate_cookie_signing_key();
    format!(
        r#"# Charter environment settings. `charter` loads ./.env automatically.

# What this deployment is. Anything other than development/test makes the
# server refuse to start without its own COOKIE_SIGNING_KEY below.
APP_ENV=development

# Signs session cookies. Generated for this project; replace it with a fresh
# one per deployment (`openssl rand -base64 64`) and keep it out of version
# control. Changing it signs every existing session out.
COOKIE_SIGNING_KEY={cookie_signing_key}

# Local Compose Postgres (see compose.yaml). `charter dev` starts it when needed.
DATABASE_URL={database_url}

# Display name shown in the docs header.
CHARTER_API_NAME="{name}"

# Public base URL; serve and dev listen on 3000, which is also this setting's default.
CHARTER_BASE_URL=http://localhost:3000

# The lgtm service's OTLP port; once compose is up, dashboards live at http://localhost:4000.
OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317

# The role the MCP read tools act as. There's no built-in default, so without this they refuse to run.
CHARTER_MCP_ROLE=user
"#
    )
}

/// Postgres role / password / database from a Charter-generated `compose.yaml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ComposePostgres {
    pub user: String,
    pub password: String,
    pub database: String,
}

impl ComposePostgres {
    /// `postgres://user:password@localhost:5432/database` for local Compose.
    #[must_use]
    pub(super) fn database_url(&self) -> String {
        format!(
            "postgres://{}:{}@localhost:5432/{}",
            self.user, self.password, self.database
        )
    }
}

/// Read `POSTGRES_USER` / `POSTGRES_PASSWORD` / `POSTGRES_DB` from Compose YAML.
///
/// Only the flat `KEY: value` shape `charter setup` writes is recognized — enough
/// to keep a newly written `.env` aligned when an existing `compose.yaml` is skipped.
#[must_use]
pub(super) fn compose_postgres_from(contents: &str) -> Option<ComposePostgres> {
    let user = compose_scalar(contents, "POSTGRES_USER")?;
    let password = compose_scalar(contents, "POSTGRES_PASSWORD")?;
    let database = compose_scalar(contents, "POSTGRES_DB")?;
    Some(ComposePostgres {
        user,
        password,
        database,
    })
}

fn compose_scalar(contents: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    for line in contents.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(&prefix) else {
            continue;
        };
        let value = rest.trim().trim_matches(|c| c == '"' || c == '\'');
        if !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_carries_the_api_name_verbatim_and_defaults_to_compose_postgres() {
        let url = "postgres://dublin_rentals:dublin_rentals@localhost:5432/dublin_rentals";
        let env = render_env("Dublin Rentals", url);

        assert!(env.contains("CHARTER_API_NAME=\"Dublin Rentals\""), "{env}");
        assert!(env.contains(&format!("DATABASE_URL={url}")), "{env}");
        assert!(!env.contains("sqlite:"), "{env}");
    }

    #[test]
    fn compose_postgres_from_reads_the_setup_template_credentials() {
        let compose = render_compose("dublin_rentals");
        let creds = compose_postgres_from(&compose).expect("creds");
        assert_eq!(creds.user, "dublin_rentals");
        assert_eq!(creds.password, "dublin_rentals");
        assert_eq!(creds.database, "dublin_rentals");
        assert_eq!(
            creds.database_url(),
            "postgres://dublin_rentals:dublin_rentals@localhost:5432/dublin_rentals"
        );
    }

    #[test]
    fn compose_uses_the_slug_for_postgres_credentials() {
        let compose = render_compose("dublin_rentals");

        assert!(
            compose.contains("POSTGRES_USER: dublin_rentals"),
            "{compose}"
        );
        assert!(compose.contains("POSTGRES_DB: dublin_rentals"), "{compose}");
    }

    #[test]
    fn compose_contains_the_lgtm_service() {
        assert!(render_compose("acme").contains("  lgtm:"));
    }

    #[test]
    fn the_postgres_healthcheck_names_the_slug_in_both_arguments() {
        let compose = render_compose("acme");

        assert!(compose.contains("pg_isready -U acme -d acme"), "{compose}");
    }

    #[test]
    fn env_sets_the_otlp_endpoint_and_the_mcp_role() {
        let env = render_env("Acme", "postgres://acme:acme@localhost:5432/acme");

        assert!(
            env.contains("OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317"),
            "{env}"
        );
        assert!(env.contains("CHARTER_MCP_ROLE=user"), "{env}");
    }

    #[test]
    fn env_declares_the_development_environment() {
        assert!(
            render_env("Acme", "postgres://acme:acme@localhost:5432/acme")
                .contains("\nAPP_ENV=development\n")
        );
    }

    /// The generated key must be one the server accepts, and must differ per
    /// project — a shared default would be a credential every reader holds.
    #[test]
    fn env_carries_a_fresh_signing_key_long_enough_to_be_accepted() {
        let key_of = |env: &str| {
            env.lines()
                .find_map(|line| line.strip_prefix("COOKIE_SIGNING_KEY="))
                .expect("env sets COOKIE_SIGNING_KEY")
                .to_owned()
        };

        let url = "postgres://acme:acme@localhost:5432/acme";
        let first = key_of(&render_env("Acme", url));
        let second = key_of(&render_env("Acme", url));

        assert!(first.len() >= 64, "key is {} bytes: {first}", first.len());
        assert_ne!(first, second);
    }

    #[test]
    fn env_pins_base_url_to_port_3000() {
        let env = render_env("Acme", "postgres://acme:acme@localhost:5432/acme");
        assert!(
            env.contains("CHARTER_BASE_URL=http://localhost:3000"),
            "{env}"
        );
        assert!(!env.contains("8000"), "{env}");
    }
}
