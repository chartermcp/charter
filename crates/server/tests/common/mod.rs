//! Shared integration-test helpers for the tests remaining in this crate
//! (e.g. `telemetry.rs`, which injects a custom otel recorder unreachable
//! from outside `server`): a throwaway Postgres testcontainer plus seeders
//! for `users` / `api_keys` and the registry (`resources`/`fields`/
//! `permissions`) fixtures. Session/cookie helpers now live in the `tests`
//! workspace member's `TestApp` harness (`tests/src/lib.rs`).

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
use db::auth::{Admins, ApiKeyOwner, ApiKeys, CreateAdmin, CreateApiKey, CreateUser, Users};
use db::{
    CreateField, CreatePermission, CreateResource, Database, Fields, Manager, Permissions,
    Resources,
};
use oidc::DevIssuer;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres as PostgresImage;
use uuid::Uuid;

/// A running Postgres testcontainer plus a connected pool (holding `_container` keeps it alive).
pub struct TestDb {
    _container: testcontainers::ContainerAsync<PostgresImage>,
    pub pool: PgPool,
}

/// Start a throwaway Postgres and apply the standard schema (registry + auth + queue + `ledger`).
pub async fn start_db() -> TestDb {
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

/// SHA-256(base64url, no pad) — matches the server's hashing of a bearer
/// token before looking it up in `api_keys.token_hash`.
pub fn hash_api_key(plaintext: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(plaintext.as_bytes());
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

/// Insert a user and return its id.
pub async fn seed_user(pool: &PgPool) -> Uuid {
    seed_user_with_role(pool, "user").await
}

/// Seed a user with an explicit `role` (`"admin"` is what passes `require_admin`).
pub async fn seed_user_with_role(pool: &PgPool, role: &str) -> Uuid {
    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));
    Users::new(db)
        .create(CreateUser {
            name: "Test User".to_owned(),
            email: format!("user-{}@example.com", Uuid::new_v4()),
            email_verified: Some(true),
            role: Some(role.to_owned()),
            ..Default::default()
        })
        .await
        .expect("create user")
        .id
}

/// Mint an API key for `user_id` and return the plaintext bearer token.
pub async fn mint_api_key(pool: &PgPool, user_id: Uuid) -> String {
    let plaintext = format!("sna_{}", Uuid::new_v4().simple());
    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));
    ApiKeys::new(db)
        .create(CreateApiKey {
            owner: ApiKeyOwner::User(user_id),
            name: None,
            token_prefix: plaintext.chars().take(6).collect(),
            token_hash: hash_api_key(&plaintext),
            expires_at: None,
        })
        .await
        .expect("create api key");
    plaintext
}

/// Audience the control plane validates against in these tests.
pub const ADMIN_AUDIENCE: &str = "charter-control-plane";

/// Seed a control-plane operator and mint a token that claims it.
///
/// Returns the issuer too: the caller must install its validator on the
/// `AppState` via `with_admin_auth`, since a `DevIssuer`'s keys exist only in
/// the process that generated them.
pub async fn seed_admin_token(pool: &PgPool) -> (DevIssuer, String) {
    let issuer = DevIssuer::generate(ADMIN_AUDIENCE).expect("generate dev issuer");
    let email = format!("admin-{}@example.test", Uuid::new_v4());

    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));
    Admins::new(db)
        .create(CreateAdmin {
            name: "Telemetry Admin".to_owned(),
            email: email.clone(),
            password_hash: None,
        })
        .await
        .expect("create admin");

    let token = issuer
        .mint(
            "telemetry-subject",
            &email,
            "Telemetry Admin",
            Duration::from_secs(300),
        )
        .expect("mint admin token");

    (issuer, token)
}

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

/// A permission spec for [`register_resource`]: `(role, action)` → fields,
/// plus an optional row-filter.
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

/// Register `name`, create its data table, add the given fields + permissions,
/// and return the new resource id (`anonymous = true` opens it to unauthenticated callers).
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
