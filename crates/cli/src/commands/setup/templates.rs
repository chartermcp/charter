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

/// Render `.env`: the database URL, display name, and observability settings.
pub(super) fn render_env(name: &str, slug: &str) -> String {
    format!(
        r#"# Charter environment settings. `charter` loads ./.env automatically.

# Matches the postgres service in compose.yaml.
DATABASE_URL=postgres://{slug}:{slug}@localhost:5432/{slug}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_carries_the_api_name_verbatim_and_the_slug_in_the_url() {
        let env = render_env("Dublin Rentals", "dublin_rentals");

        assert!(env.contains("CHARTER_API_NAME=\"Dublin Rentals\""), "{env}");
        assert!(
            env.contains(
                "DATABASE_URL=postgres://dublin_rentals:dublin_rentals@localhost:5432/dublin_rentals"
            ),
            "{env}"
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
        let env = render_env("Acme", "acme");

        assert!(
            env.contains("OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317"),
            "{env}"
        );
        assert!(env.contains("CHARTER_MCP_ROLE=user"), "{env}");
    }

    #[test]
    fn env_pins_base_url_to_port_3000() {
        let env = render_env("Acme", "acme");
        assert!(
            env.contains("CHARTER_BASE_URL=http://localhost:3000"),
            "{env}"
        );
        assert!(!env.contains("8000"), "{env}");
    }
}
