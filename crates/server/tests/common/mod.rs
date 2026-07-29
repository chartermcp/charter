//! Shared integration-test helpers: a throwaway Postgres testcontainer plus
//! seeders for the auth tables (`users` / `api_keys` / `sessions`) and a
//! signed-session-cookie minter that mirrors the server's cookie scheme.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::missing_const_for_fn,
    clippy::str_to_string
)]

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{Duration as ChronoDuration, Utc};
use db::auth::{ApiKeys, CreateApiKey, CreateSession, CreateUser, Sessions, Users};
use db::{
    CreateField, CreatePermission, CreateResource, Database, Fields, Manager, Permissions,
    Resources,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres as PostgresImage;
use uuid::Uuid;

/// The cookie signing key the tests pass to `AppState::with_cookie_key`, reused
/// here to sign session cookies. Must be >= 64 bytes for `cookie::Key::from`.
pub const COOKIE_KEY: &[u8] =
    b"charter-server-integration-test-cookie-signing-key-aaaaaaaaaaaaaaaaaaaaaa";

/// Matches `services::auth::cookies::SESSION_COOKIE_NAME`.
pub const SESSION_COOKIE_NAME: &str = "charter_auth_session_token";

/// A running Postgres testcontainer plus a connected pool. Holding `_container`
/// keeps the container alive for the lifetime of the test.
pub struct TestDb {
    _container: testcontainers::ContainerAsync<PostgresImage>,
    pub pool: PgPool,
}

/// Start a throwaway Postgres, connect a pool, apply the standard schema
/// (registry + auth + queue tables, plus the `ledger` module), and stamp the
/// `setup` table as installed so the `require_setup` gate opens.
///
/// Most tests drive the data/auth/metadata planes, which are all closed until
/// install; stamping here keeps them green without running the real install
/// flow. Tests that exercise install itself use [`start_db_uninstalled`].
pub async fn start_db() -> TestDb {
    let db = start_db_uninstalled().await;
    mark_installed(&db.pool).await;
    db
}

/// Like [`start_db`], but leaves the `setup` table empty (not installed) so the
/// setup/gating tests can drive the real `POST /v1/metadata/setup` flow.
pub async fn start_db_uninstalled() -> TestDb {
    let container = PostgresImage::default()
        .with_tag("17-alpine")
        .start()
        .await
        .expect("start postgres container");

    let host = container.get_host().await.expect("container host");
    let port = container
        .get_host_port_ipv4(5432)
        .await
        .expect("container port");
    let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .expect("connect to test postgres");

    db::ensure_schema(&pool, &[ledger::STATEMENTS])
        .await
        .expect("apply schema");

    TestDb {
        _container: container,
        pool,
    }
}

/// Stamp the singleton `setup` row as installed. `installed_by` is nullable, so
/// no user row is required. Idempotent via the `_setup_singleton` unique index.
pub async fn mark_installed(pool: &PgPool) {
    sqlx::query(
        "INSERT INTO setup (started_at, installed_at) VALUES (CURRENT_DATE, CURRENT_DATE) \
         ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await
    .expect("stamp setup installed");
}

/// SHA-256(base64url, no pad) — the same hashing the server applies to a bearer
/// token before looking it up in `api_keys.key`.
pub fn hash_api_key(plaintext: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(plaintext.as_bytes());
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

/// Insert a user and return its id.
pub async fn seed_user(pool: &PgPool) -> Uuid {
    Users::new(pool.clone())
        .create(CreateUser {
            name: "Test User".to_owned(),
            email: format!("user-{}@example.com", Uuid::new_v4()),
            email_verified: Some(true),
            role: Some("user".to_owned()),
            ..Default::default()
        })
        .await
        .expect("create user")
        .id
}

/// Mint an API key for `user_id`, persist its hash, and return the plaintext
/// token to send as `Authorization: Bearer <token>`.
pub async fn mint_api_key(pool: &PgPool, user_id: Uuid) -> String {
    let plaintext = format!("sna_{}", Uuid::new_v4().simple());
    let key_hash = hash_api_key(&plaintext);
    ApiKeys::new(pool.clone())
        .create(CreateApiKey {
            user_id,
            key_hash,
            ..Default::default()
        })
        .await
        .expect("create api key");
    plaintext
}

/// Overwrite a user's `role` column — the metadata gating tests promote a
/// freshly-seeded user to the admin role (default `"admin"`).
pub async fn set_role(pool: &PgPool, user_id: Uuid, role: &str) {
    sqlx::query("UPDATE users SET role = $1 WHERE id = $2")
        .bind(role)
        .bind(user_id)
        .execute(pool)
        .await
        .expect("set user role");
}

/// Create a live (1 h) session for `user_id` and return its opaque token.
pub async fn mint_session(pool: &PgPool, user_id: Uuid) -> String {
    let token = Uuid::new_v4().simple().to_string();
    Sessions::new(pool.clone())
        .create(CreateSession {
            user_id,
            token: token.clone(),
            expires_at: Utc::now() + ChronoDuration::hours(1),
            ip_address: None,
            user_agent: None,
        })
        .await
        .expect("create session");
    token
}

// ---------------------------------------------------------------------------
// Registry fixtures: build resources + fields + permissions directly through
// the `db` repositories (the server data plane needs a matched `(role, action)`
// permission and a projected field set, unlike the earlier bare-resource
// smoke tests).
// ---------------------------------------------------------------------------

/// A field spec for [`register_resource`]. Defaults mirror `CreateField`'s
/// (`required`/`sortable`/`searchable` off); flip the flags a test needs.
pub struct FieldSpec {
    pub name: &'static str,
    pub field_type: &'static str,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub enum_values: Option<Value>,
    pub relations: Option<Value>,
}

impl FieldSpec {
    pub fn new(name: &'static str, field_type: &'static str) -> Self {
        Self {
            name,
            field_type,
            required: false,
            sortable: false,
            searchable: false,
            enum_values: None,
            relations: None,
        }
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }

    pub fn searchable(mut self) -> Self {
        self.searchable = true;
        self
    }

    pub fn relation(mut self, resource: &str) -> Self {
        self.field_type = "relation";
        self.relations = Some(json!({
            "resource": resource, "field": "id", "type": "many-to-one"
        }));
        self
    }
}

/// A permission spec for [`register_resource`]: which `(role, action)` gets
/// which fields, plus an optional row-filter.
pub struct PermSpec {
    pub role: &'static str,
    pub action: &'static str,
    pub fields: Vec<&'static str>,
    pub filters: Option<Value>,
}

impl PermSpec {
    pub fn new(role: &'static str, action: &'static str, fields: &[&'static str]) -> Self {
        Self {
            role,
            action,
            fields: fields.to_vec(),
            filters: None,
        }
    }

    pub fn with_filters(mut self, filters: Value) -> Self {
        self.filters = Some(filters);
        self
    }
}

/// Register `name` in the registry (enabled, non-anonymous by default),
/// create its data table, add the given fields + permissions, and return the
/// new resource id. `anonymous = true` opens the resource to unauthenticated
/// callers.
pub async fn register_resource(
    pool: &PgPool,
    name: &str,
    anonymous: bool,
    fields: &[FieldSpec],
    perms: &[PermSpec],
) -> Uuid {
    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));

    let resource = Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: name.to_owned(),
            enabled: Some(true),
            allow_anonymous_access: Some(anonymous),
            ..Default::default()
        })
        .await
        .expect("register resource");

    Manager::new(pool.clone())
        .ensure_table(name)
        .await
        .expect("create data table");

    let field_repo = Fields::new(Arc::clone(&db));
    for spec in fields {
        field_repo
            .create(CreateField {
                resource_id: resource.id,
                name: spec.name.to_owned(),
                field_type: spec.field_type.to_owned(),
                required: Some(spec.required),
                sortable: Some(spec.sortable),
                searchable: Some(spec.searchable),
                enum_values: spec.enum_values.clone(),
                relations: spec.relations.clone(),
                ..Default::default()
            })
            .await
            .expect("create field");
    }

    let perm_repo = Permissions::new(Arc::clone(&db));
    for spec in perms {
        perm_repo
            .create(CreatePermission {
                resource_id: resource.id,
                role: spec.role.to_owned(),
                action: spec.action.to_owned(),
                fields: json!(spec.fields),
                filters: spec.filters.clone(),
                checks: None,
            })
            .await
            .expect("create permission");
    }

    resource.id
}

/// Sign `token` into the value of a `Cookie:` header, using the same key and
/// cookie name the server verifies against. Returns the full `name=value` pair.
pub fn signed_session_cookie(token: &str) -> String {
    use cookie::{Cookie, CookieJar, Key};

    let key = Key::from(COOKIE_KEY);
    let mut jar = CookieJar::new();
    jar.signed_mut(&key)
        .add(Cookie::new(SESSION_COOKIE_NAME, token.to_owned()));
    let value = jar
        .get(SESSION_COOKIE_NAME)
        .expect("signed cookie present")
        .value()
        .to_owned();
    format!("{SESSION_COOKIE_NAME}={value}")
}
