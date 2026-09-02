//! Templates for `charter setup`: the compose services, the `.env` settings,
//! and the bundled Keycloak realm export, rendered per project.

/// Appended to the compose services when `--keycloak` is requested. Kept as
/// one block rather than duplicated across two full templates, since nothing
/// in it is slug-dependent.
const KEYCLOAK_SERVICE: &str = r#"
  # Identity provider for the control plane. Behind a profile, so a plain
  # `docker compose up` still starts only postgres + lgtm:
  #
  #   docker compose --profile keycloak up -d
  #
  # `charter dev` does not need this — it runs its own in-process issuer. Reach
  # for Keycloak when you want to exercise the production path: OIDC discovery,
  # JWKS fetching, and real token validation.
  #
  #   OIDC_ISSUER_URL=http://localhost:8081/realms/charter-dev
  #   OIDC_AUDIENCE=charter-control-plane
  #
  # Then create the matching operator, since Charter never provisions one from
  # a login:  charter admin create --email dev@charter.test --name 'Dev Operator'
  keycloak:
    image: quay.io/keycloak/keycloak:26.0
    command: start-dev --import-realm
    environment:
      # Renamed in Keycloak 26; the old KEYCLOAK_ADMIN pair is deprecated.
      KC_BOOTSTRAP_ADMIN_USERNAME: admin
      KC_BOOTSTRAP_ADMIN_PASSWORD: admin
      # Health endpoints are off unless asked for, and they live on the
      # management port (9000), not the HTTP port.
      KC_HEALTH_ENABLED: "true"
    ports:
      - "8081:8080" # Keycloak HTTP (admin console + realm endpoints)
      - "9001:9000" # management: health/metrics
    volumes:
      - ./deploy/keycloak/realm-charter-dev.json:/opt/keycloak/data/import/realm-charter-dev.json:ro
    healthcheck:
      # The image ships neither curl nor wget, so probe over bash's /dev/tcp.
      # `CMD-SHELL` would use `sh`, which has no such redirection — hence the
      # explicit `bash`.
      test:
        [
          "CMD",
          "bash",
          "-c",
          "exec 3<>/dev/tcp/127.0.0.1/9000; printf 'GET /health/ready HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n' >&3; grep -q '"status": "UP"' <&3",
        ]
      interval: 5s
      timeout: 5s
      retries: 30
      start_period: 20s
    profiles: ["keycloak"]
"#;

/// Trailing `volumes:` block, identical whether or not Keycloak is included
/// — it mounts a project file rather than a named volume.
const COMPOSE_VOLUMES: &str = r"
volumes:
  postgres_data:
  grafana-data:
  prometheus-data:
  loki-data:
";

/// Render `compose.yaml`: postgres and lgtm always, Keycloak only when asked.
pub(super) fn render_compose(slug: &str, keycloak: bool) -> String {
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

    if keycloak {
        compose.push_str(KEYCLOAK_SERVICE);
    }
    compose.push_str(COMPOSE_VOLUMES);
    compose
}

/// Appended to `.env` when Keycloak is not part of the project.
const NO_KEYCLOAK_ENV: &str = r"
# The control plane stays disabled until an identity provider is configured;
# re-run `charter setup` to add Keycloak.
";

/// Appended to `.env` when Keycloak is part of the project.
const KEYCLOAK_ENV: &str = r"
# Points at the bundled Keycloak, started with `docker compose --profile keycloak up -d`.
OIDC_ISSUER_URL=http://localhost:8081/realms/charter-dev
OIDC_AUDIENCE=charter-control-plane
";

/// Render `.env`: the database URL, display name, and observability settings
/// always; the OIDC settings only when Keycloak is part of the project.
pub(super) fn render_env(name: &str, slug: &str, keycloak: bool) -> String {
    let mut env = format!(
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
    );

    if keycloak {
        env.push_str(KEYCLOAK_ENV);
    } else {
        env.push_str(NO_KEYCLOAK_ENV);
    }
    env
}

/// The bundled Keycloak realm import, matched to `OIDC_ISSUER_URL` in
/// [`render_env`]. Not templated on the project name: the realm segment must
/// stay `charter-dev` so the two can't drift apart.
pub(super) const REALM_JSON: &str = r#"{
  "realm": "charter-dev",
  "enabled": true,
  "displayName": "Charter (development)",
  "sslRequired": "none",
  "registrationAllowed": false,
  "loginWithEmailAllowed": true,
  "clients": [
    {
      "clientId": "charter-control-plane",
      "name": "Charter control plane",
      "description": "Charter validates this client's access tokens; it never exchanges a code, so no secret is needed.",
      "enabled": true,
      "publicClient": true,
      "standardFlowEnabled": true,
      "directAccessGrantsEnabled": true,
      "serviceAccountsEnabled": false,
      "redirectUris": ["http://localhost:3000/*", "http://localhost:8000/*"],
      "webOrigins": ["+"],
      "defaultClientScopes": ["basic", "profile", "email", "roles", "web-origins"],
      "protocolMappers": [
        {
          "name": "charter-audience",
          "protocol": "openid-connect",
          "protocolMapper": "oidc-audience-mapper",
          "consentRequired": false,
          "config": {
            "included.client.audience": "charter-control-plane",
            "access.token.claim": "true",
            "id.token.claim": "false"
          }
        }
      ]
    }
  ],
  "users": [
    {
      "username": "dev",
      "email": "dev@charter.test",
      "emailVerified": true,
      "firstName": "Dev",
      "lastName": "Operator",
      "enabled": true,
      "credentials": [{ "type": "password", "value": "dev", "temporary": false }],
      "realmRoles": ["default-roles-charter-dev"]
    }
  ]
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_carries_the_api_name_verbatim_and_the_slug_in_the_url() {
        let env = render_env("Dublin Rentals", "dublin_rentals", false);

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
        let compose = render_compose("dublin_rentals", false);

        assert!(
            compose.contains("POSTGRES_USER: dublin_rentals"),
            "{compose}"
        );
        assert!(compose.contains("POSTGRES_DB: dublin_rentals"), "{compose}");
    }

    #[test]
    fn compose_always_contains_the_lgtm_service() {
        assert!(render_compose("acme", false).contains("  lgtm:"));
        assert!(render_compose("acme", true).contains("  lgtm:"));
    }

    #[test]
    fn compose_omits_keycloak_when_false_and_includes_it_when_true() {
        let without = render_compose("acme", false);
        let with = render_compose("acme", true);

        assert!(!without.contains("keycloak:"), "{without}");
        assert!(with.contains("  keycloak:"), "{with}");
        assert!(with.contains(r#"profiles: ["keycloak"]"#), "{with}");
    }

    #[test]
    fn the_postgres_healthcheck_names_the_slug_in_both_arguments() {
        let compose = render_compose("acme", false);

        assert!(compose.contains("pg_isready -U acme -d acme"), "{compose}");
    }

    #[test]
    fn env_sets_the_otlp_endpoint_and_the_mcp_role_in_both_variants() {
        for keycloak in [false, true] {
            let env = render_env("Acme", "acme", keycloak);

            assert!(
                env.contains("OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317"),
                "{env}"
            );
            assert!(env.contains("CHARTER_MCP_ROLE=user"), "{env}");
        }
    }

    #[test]
    fn env_pins_base_url_to_port_3000() {
        let env = render_env("Acme", "acme", false);
        assert!(
            env.contains("CHARTER_BASE_URL=http://localhost:3000"),
            "{env}"
        );
        assert!(!env.contains("8000"), "{env}");
    }

    #[test]
    fn env_omits_oidc_vars_when_keycloak_is_false_and_sets_both_when_true() {
        let without = render_env("Acme", "acme", false);
        let with = render_env("Acme", "acme", true);

        assert!(!without.contains("OIDC_ISSUER_URL"), "{without}");
        assert!(!without.contains("OIDC_AUDIENCE"), "{without}");
        assert!(
            with.contains("OIDC_ISSUER_URL=http://localhost:8081/realms/charter-dev"),
            "{with}"
        );
        assert!(
            with.contains("OIDC_AUDIENCE=charter-control-plane"),
            "{with}"
        );
    }

    #[test]
    fn the_oidc_issuer_url_in_the_env_matches_the_realm_in_realm_json() {
        assert!(
            REALM_JSON.contains(r#""realm": "charter-dev""#),
            "{REALM_JSON}"
        );

        let env = render_env("Acme", "acme", true);
        assert!(env.contains("/realms/charter-dev"), "{env}");
    }

    #[test]
    fn realm_json_parses_as_json() {
        serde_json::from_str::<serde_json::Value>(REALM_JSON).unwrap();
    }
}
