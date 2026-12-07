//! Shared helpers for crate-local tests (e.g. `telemetry.rs`, which injects a
//! custom otel recorder unreachable from outside `charter_http`): shared Postgres
//! (one transaction per test) plus seeders for `users` / `api_keys` and the
//! registry (`resources` / `fields` / `permissions`) fixtures.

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

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use database::db::auth::{ApiKeys, CreateApiKey, CreateUser, Users};
use database::db::testing::TransactionGuard;
use database::db::{
    AttachField, CreateField, CreatePermission, CreateResource, Database, Fields, Manager, Permissions, ResourceFields,
    Resources,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres as PostgresImage;
use tokio::sync::OnceCell;
use uuid::Uuid;

struct SharedServer {
    url: String,
    _container: Option<testcontainers::ContainerAsync<PostgresImage>>,
}

static SERVER: OnceCell<SharedServer> = OnceCell::const_new();

async fn database_url() -> &'static str {
    shared_database_url().await
}

/// Postgres URL for this test process, starting a container when
/// `TEST_DATABASE_URL` is unset.
pub async fn shared_database_url() -> &'static str {
    SERVER.get_or_init(init_server).await.url.as_str()
}

async fn init_server() -> SharedServer {
    if let Some(url) = database::db::testing::configured_database_url() {
        return SharedServer { url, _container: None };
    }
    let container = PostgresImage::default()
        .with_tag("17-alpine")
        .start()
        .await
        .expect("start postgres container");
    let host = container.get_host().await.expect("container host");
    let port = container.get_host_port_ipv4(5432).await.expect("container port");
    let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");
    SharedServer {
        url,
        _container: Some(container),
    }
}

/// The shared Postgres, inside this test's transaction.
pub struct TestDb {
    _guard: TransactionGuard,
    pub pool: PgPool,
}

/// Connect to the shared Postgres and apply the schema if this process has not yet.
pub async fn start_db() -> TestDb {
    // Telemetry covers a failed sign-in path that runs `verify_dummy`; keep that
    // on cheap Argon2 params so signup-heavy paths stay fast in tests.
    charter_http::password::enable_fast_hashing_for_tests();

    let url = database_url().await;
    let guard = database::db::testing::connect_transactional(url)
        .await
        .expect("open transactional postgres");
    let pool = guard.pool().clone();
    TestDb { _guard: guard, pool }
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
    let db: Arc<dyn Database> = Arc::new(database::db::Postgres::new(pool.clone()));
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
    let plaintext = format!("crt_{}", Uuid::new_v4().simple());
    let db: Arc<dyn Database> = Arc::new(database::db::Postgres::new(pool.clone()));
    ApiKeys::new(db)
        .create(CreateApiKey {
            user_id,
            name: None,
            token_prefix: plaintext.chars().take(6).collect(),
            token_hash: hash_api_key(&plaintext),
            expires_at: None,
        })
        .await
        .expect("create api key");
    plaintext
}

/// Seed a control-plane operator and return a plaintext API key they own.
pub async fn seed_admin_key(pool: &PgPool) -> String {
    let db: Arc<dyn Database> = Arc::new(database::db::Postgres::new(pool.clone()));
    let users = Users::new(db);
    let user = users
        .create(CreateUser {
            name: "Telemetry Admin".to_owned(),
            email: format!("admin-{}@example.test", Uuid::new_v4()),
            email_verified: Some(true),
            role: Some("user".to_owned()),
            ..Default::default()
        })
        .await
        .expect("create admin user");
    users
        .set_admin_since(user.id, Some(user.created_at))
        .await
        .expect("set admin_since")
        .expect("user exists");

    mint_api_key(pool, user.id).await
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

    pub fn relation_named(mut self, resource: &str, name: &str) -> Self {
        self.field_type = "relation";
        self.relations = Some(json!({
            "resource": resource, "field": "id", "type": "many-to-one", "name": name
        }));
        self
    }

    /// Set `relations.onDelete` (`cascade`, `restrict`, or `none`). Requires
    /// [`Self::relation`] (or an equivalent `relations` object) first.
    pub fn on_delete(mut self, policy: &str) -> Self {
        if let Some(Value::Object(map)) = self.relations.as_mut() {
            map.insert("onDelete".to_owned(), json!(policy));
        }
        self
    }
}

/// A permission spec for [`register_resource`]: `(role, action)` → fields,
/// plus optional row-filters / write checks.
pub struct PermSpec {
    pub role: &'static str,
    pub action: &'static str,
    pub fields: Vec<&'static str>,
    pub filters: Option<Value>,
    pub checks: Option<Value>,
}

impl PermSpec {
    pub fn new(role: &'static str, action: &'static str, fields: &[&'static str]) -> Self {
        Self {
            role,
            action,
            fields: fields.to_vec(),
            filters: None,
            checks: None,
        }
    }

    pub fn with_filters(mut self, filters: Value) -> Self {
        self.filters = Some(filters);
        self
    }

    pub fn with_checks(mut self, checks: Value) -> Self {
        self.checks = Some(checks);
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
    let db: Arc<dyn Database> = Arc::new(database::db::Postgres::new(pool.clone()));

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
    let resource_field_repo = ResourceFields::new(Arc::clone(&db));
    for spec in fields {
        // Reuse catalog rows when present (e.g. built-in `auth_users` seeds `name`/`email`).
        let field = if let Some(existing) = field_repo
            .get_by_name(spec.name)
            .await
            .expect("lookup field definition")
        {
            existing
        } else {
            field_repo
                .create(CreateField {
                    name: spec.name.to_owned(),
                    field_type: spec.field_type.to_owned(),
                    enum_values: spec.enum_values.clone(),
                    relations: spec.relations.clone(),
                    ..Default::default()
                })
                .await
                .expect("create field definition")
        };
        resource_field_repo
            .attach(AttachField {
                resource_id: resource.id,
                field_id: field.id,
                required: Some(spec.required),
                sortable: Some(spec.sortable),
                searchable: Some(spec.searchable),
                ..Default::default()
            })
            .await
            .expect("attach field to resource");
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
                checks: spec.checks.clone(),
            })
            .await
            .expect("create permission");
    }

    resource.id
}
