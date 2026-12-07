//! Built-in read-only `auth_users` resource backed by `metadata_users`.
//!
//! The physical shape is the `auth_users` SQL view (migration `0012_auth_users`).
//! This module seeds the registry row, field catalog bindings, and the default
//! Read permission for role `user` with `fields = ["name"]` (F4b). Collection
//! listing is refused in the data plane; never allow anonymous access.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::db::{DatabaseError, FieldRow, PermissionRow, Pool, ResourceRow, Result, TransactionExt, database_for_pool};
use crate::{AUTH_USERS_RESOURCE, is_auth_users_resource};

/// Reserved resource name. Apps may still declare a separate `users` resource.
pub const RESOURCE_NAME: &str = AUTH_USERS_RESOURCE;

/// Attribute fields exposed on the view / registry (whitelist).
pub const FIELD_NAME: &str = "name";
pub const FIELD_EMAIL: &str = "email";

/// Default Read role seeded when the built-in resource is first created.
pub const DEFAULT_READ_ROLE: &str = "user";

/// Transaction-scoped advisory lock key for serializing this seed across
/// processes. Distinct from the test-suite lock in `db::testing`.
const SEED_LOCK_KEY: i64 = 0x4155_5F53; // "AU_S"

/// True when `name` is the built-in auth account resource.
#[must_use]
pub fn is_auth_users(name: &str) -> bool {
    is_auth_users_resource(name)
}

/// Refuse declaring or mounting an app resource on this name.
pub fn reject_if_reserved(name: &str) -> std::result::Result<(), (&'static str, String)> {
    if is_auth_users(name) {
        return Err((
            "reserved",
            format!(
                "`{RESOURCE_NAME}` is Charter's built-in signed-up account resource; \
                 choose another name for an app table"
            ),
        ));
    }
    Ok(())
}

/// How far a seed attempt should run before committing.
#[derive(Debug, Clone, Copy, Default)]
enum SeedMode {
    /// Full seed: resource, fields, bindings, and (on first create) default Read.
    #[default]
    Complete,
    /// Test-only: insert the resource row, then fail before further writes so
    /// the transaction rolls back.
    #[cfg(test)]
    AbortAfterResource,
}

/// Seed the built-in `auth_users` registry rows if missing.
///
/// Runs as one transaction on a single connection: takes
/// `pg_advisory_xact_lock` first, then inserts the resource, catalog fields,
/// bindings, and (when this transaction creates the resource) the default Read
/// permission for role `user`. Concurrent callers block on the lock, then see
/// the winner's committed rows and no-op. A failure mid-seed rolls the whole
/// transaction back, so a half-seeded state cannot persist. Does not recreate a
/// deleted default permission after the resource already exists.
///
/// # Errors
///
/// Database failures while reading or inserting registry rows.
pub async fn ensure_builtin(pool: &Pool) -> Result<()> {
    ensure_builtin_with(pool, SeedMode::Complete).await
}

async fn ensure_builtin_with(pool: &Pool, mode: SeedMode) -> Result<()> {
    let db = database_for_pool(pool, otel::noop());
    let mut tx = db.begin().await?;

    // Same connection as the rest of the seed: transaction-scoped lock cannot
    // deadlock a single-connection pool the way a separate session lock would.
    // Project jsonb so `Database::execute`'s column-0 decode stays happy; the
    // void lock result is only used for its blocking side effect.
    tx.execute(
        "SELECT to_jsonb(true) WHERE pg_advisory_xact_lock($1) IS NULL",
        &[json!(SEED_LOCK_KEY)],
    )
    .await?;

    let existing = load_resource(&mut *tx).await?;
    let (resource, created_resource) = if let Some(row) = existing {
        (row, false)
    } else {
        let row = insert_resource(&mut *tx).await?;
        (row, true)
    };

    if !resource.read_only || resource.allow_anonymous_access || !resource.enabled {
        force_builtin_flags(&mut *tx, resource.id).await?;
    }

    #[cfg(test)]
    if matches!(mode, SeedMode::AbortAfterResource) && created_resource {
        // Fail before fields/bindings/permission so drop rolls the resource
        // insert back with the rest of the transaction.
        return Err(DatabaseError::Internal("test abort after auth_users resource insert".to_owned()).into());
    }
    #[cfg(not(test))]
    let _ = mode;

    let name_field = ensure_field(&mut *tx, FIELD_NAME, "Name").await?;
    let email_field = ensure_field(&mut *tx, FIELD_EMAIL, "Email").await?;
    ensure_binding(&mut *tx, resource.id, name_field).await?;
    ensure_binding(&mut *tx, resource.id, email_field).await?;

    // Seed-once: only the transaction that created the resource inserts the
    // default Read row, so an operator who later changes or deletes it is not
    // overridden on the next migrate/import.
    if created_resource {
        ensure_default_read(&mut *tx, resource.id).await?;
    }

    tx.commit().await?;
    Ok(())
}

async fn load_resource(tx: &mut dyn crate::db::Transaction) -> Result<Option<ResourceRow>> {
    let rows = tx
        .query_as::<ResourceRow>(
            "SELECT to_jsonb(r) FROM metadata_resources r WHERE r.name = $1",
            &[json!(RESOURCE_NAME)],
        )
        .await?;
    Ok(rows.into_iter().next())
}

async fn insert_resource(tx: &mut dyn crate::db::Transaction) -> Result<ResourceRow> {
    let rows = tx
        .query_as::<ResourceRow>(
            "WITH inserted AS (
                 INSERT INTO metadata_resources
                     (name, description, enabled, read_only, allow_anonymous_access)
                 VALUES ($1, $2, true, true, false)
                 RETURNING *
             )
             SELECT to_jsonb(inserted) FROM inserted",
            &[
                json!(RESOURCE_NAME),
                json!("Signed-up accounts (read-only; backed by metadata_users)"),
            ],
        )
        .await?;
    rows.into_iter()
        .next()
        .ok_or_else(|| DatabaseError::Internal("INSERT auth_users resource produced no row".to_owned()).into())
}

async fn force_builtin_flags(tx: &mut dyn crate::db::Transaction, id: Uuid) -> Result<()> {
    tx.execute(
        "UPDATE metadata_resources SET
             enabled = true,
             read_only = true,
             allow_anonymous_access = false,
             updated_at = now()
         WHERE id = $1::uuid",
        &[json!(id)],
    )
    .await?;
    Ok(())
}

async fn ensure_field(tx: &mut dyn crate::db::Transaction, name: &str, display_name: &str) -> Result<Uuid> {
    if let Some(row) = load_field(tx, name).await? {
        return Ok(row.id);
    }
    // Under the seed lock another `ensure_builtin` cannot race this insert. A
    // unique violation here would abort the Postgres transaction, so do not
    // catch-and-continue — surface it and let the caller retry after rollback.
    let rows = tx
        .query_as::<FieldRow>(
            "WITH inserted AS (
                 INSERT INTO metadata_fields (name, field_type, display_name)
                 VALUES ($1, 'string', $2)
                 RETURNING *
             )
             SELECT to_jsonb(inserted) FROM inserted",
            &[json!(name), json!(display_name)],
        )
        .await?;
    rows.into_iter()
        .next()
        .map(|row| row.id)
        .ok_or_else(|| DatabaseError::Internal(format!("INSERT field `{name}` produced no row")).into())
}

async fn load_field(tx: &mut dyn crate::db::Transaction, name: &str) -> Result<Option<FieldRow>> {
    let rows = tx
        .query_as::<FieldRow>(
            "SELECT to_jsonb(f) FROM metadata_fields f WHERE f.name = $1",
            &[json!(name)],
        )
        .await?;
    Ok(rows.into_iter().next())
}

async fn ensure_binding(tx: &mut dyn crate::db::Transaction, resource_id: Uuid, field_id: Uuid) -> Result<()> {
    let existing = tx
        .query_as::<bool>(
            "SELECT to_jsonb(EXISTS (
                 SELECT 1 FROM metadata_resource_fields
                 WHERE resource_id = $1::uuid AND field_id = $2::uuid
             ))",
            &[json!(resource_id), json!(field_id)],
        )
        .await?;
    if existing.first().copied().unwrap_or(false) {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO metadata_resource_fields
             (resource_id, field_id, required, sortable, searchable, is_unique)
         VALUES ($1::uuid, $2::uuid, false, false, false, false)",
        &[json!(resource_id), json!(field_id)],
    )
    .await?;
    Ok(())
}

async fn ensure_default_read(tx: &mut dyn crate::db::Transaction, resource_id: Uuid) -> Result<()> {
    let existing = tx
        .query_as::<PermissionRow>(
            "SELECT to_jsonb(p) FROM metadata_permissions p
             WHERE p.resource_id = $1::uuid AND p.role = $2 AND p.action = 'read'",
            &[json!(resource_id), json!(DEFAULT_READ_ROLE)],
        )
        .await?;
    if existing.into_iter().next().is_some() {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO metadata_permissions (resource_id, role, action, fields)
         VALUES ($1::uuid, $2, 'read', $3::jsonb)",
        &[json!(resource_id), json!(DEFAULT_READ_ROLE), json!([FIELD_NAME])],
    )
    .await?;
    Ok(())
}

/// Default attribute names when a self-read fallback applies (no permission row).
#[must_use]
pub fn default_self_fields() -> Value {
    json!([FIELD_NAME])
}

/// Row-scope filter that admits only the caller's own `auth_users` row.
///
/// Shared by direct reads, HTTP grant, and `?include=` planning so the self-row
/// rule cannot drift across those paths.
#[must_use]
pub fn self_row_filter(user_id: Uuid) -> crate::db::DbFilter {
    crate::db::DbFilter {
        field: "id".to_owned(),
        kind: crate::db::FieldKind::Text,
        op: crate::db::DbFilterOp::Eq,
        value: crate::db::DbFilterValue::Text(user_id.to_string()),
        column: Some(crate::db::DbColumn::Id),
        relation: None,
        ref_table: None,
        or_group: None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures::future::join_all;
    use serde_json::json;

    use super::{
        DEFAULT_READ_ROLE, FIELD_EMAIL, FIELD_NAME, RESOURCE_NAME, SeedMode, ensure_builtin, ensure_builtin_with,
        is_auth_users, reject_if_reserved,
    };
    use crate::db::{
        Permissions, PermissionsFilter, ResourceFields, ResourceFieldsFilter, Resources, database_for_pool,
    };

    #[test]
    fn recognizes_the_reserved_name() {
        assert!(is_auth_users(RESOURCE_NAME));
        assert!(!is_auth_users("users"));
        assert!(!is_auth_users("Auth_users"));
    }

    #[test]
    fn reject_if_reserved_names_auth_users() {
        let (code, _) = reject_if_reserved(RESOURCE_NAME).expect_err("reserved");
        assert_eq!(code, "reserved");
        assert!(reject_if_reserved("users").is_ok());
    }

    #[test]
    fn whitelist_is_name_and_email_only() {
        assert_eq!(FIELD_NAME, "name");
        assert_eq!(FIELD_EMAIL, "email");
    }

    #[tokio::test]
    async fn ensure_builtin_survives_concurrent_callers() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 8)
            .await
            .expect("private database");
        let pool = crate::Pool::new(private.pool().clone());
        let db = database_for_pool(&pool, otel::noop());

        clear_auth_users_registry(db.as_ref()).await.expect("clear seeded rows");

        let results = join_all((0..16).map(|_| {
            let pool = crate::Pool::new(private.pool().clone());
            async move { ensure_builtin(&pool).await }
        }))
        .await;

        for (i, result) in results.into_iter().enumerate() {
            result.unwrap_or_else(|err| panic!("caller {i} failed: {err}"));
        }

        assert_fully_seeded(Arc::clone(&db)).await;
    }

    #[tokio::test]
    async fn ensure_builtin_recovers_when_winner_fails_mid_seed() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 8)
            .await
            .expect("private database");
        let pool = crate::Pool::new(private.pool().clone());
        let db = database_for_pool(&pool, otel::noop());

        clear_auth_users_registry(db.as_ref()).await.expect("clear seeded rows");

        // Race a mid-seed abort against a complete seed. The abort rolls back
        // under the same advisory lock; the complete caller then seeds fully.
        let abort_pool = crate::Pool::new(private.pool().clone());
        let complete_pool = crate::Pool::new(private.pool().clone());
        let (abort, complete) = tokio::join!(
            ensure_builtin_with(&abort_pool, SeedMode::AbortAfterResource),
            ensure_builtin_with(&complete_pool, SeedMode::Complete),
        );

        assert!(
            complete.is_ok(),
            "complete seed must succeed after/with abort: {complete:?}"
        );
        // Abort either failed mid-seed (rolled back) or found the completed
        // resource and returned without creating — either leaves a full seed.
        drop(abort);

        assert_fully_seeded(Arc::clone(&db)).await;

        // Sequential proof: a lone abort leaves nothing half-written.
        clear_auth_users_registry(db.as_ref()).await.expect("clear again");
        let aborted = ensure_builtin_with(&pool, SeedMode::AbortAfterResource).await;
        assert!(aborted.is_err(), "abort mode must fail: {aborted:?}");
        let resources = Resources::new(Arc::clone(&db));
        assert!(
            resources.find(RESOURCE_NAME).await.expect("find").is_none(),
            "aborted seed must not leave an auth_users resource"
        );

        ensure_builtin(&pool).await.expect("seed after abort");
        assert_fully_seeded(db).await;
    }

    async fn assert_fully_seeded(db: Arc<dyn crate::db::Database>) {
        let resources = Resources::new(Arc::clone(&db));
        let loaded = resources
            .find(RESOURCE_NAME)
            .await
            .expect("find")
            .expect("auth_users present");
        assert!(loaded.resource.read_only);
        assert!(!loaded.resource.allow_anonymous_access);
        assert!(loaded.resource.enabled);

        let bindings = ResourceFields::new(Arc::clone(&db))
            .list(ResourceFieldsFilter {
                resource_id: Some(loaded.resource.id),
            })
            .await
            .expect("list bindings");
        let bound: Vec<&str> = bindings.iter().map(|b| b.name.as_str()).collect();
        assert!(bound.contains(&FIELD_NAME), "{bound:?}");
        assert!(bound.contains(&FIELD_EMAIL), "{bound:?}");
        assert_eq!(bound.len(), 2, "{bound:?}");

        let perms = Permissions::new(db)
            .list(PermissionsFilter {
                resource_id: Some(loaded.resource.id),
                role: Some(DEFAULT_READ_ROLE.to_owned()),
            })
            .await
            .expect("list permissions");
        let read = perms.iter().filter(|p| p.action == "read").collect::<Vec<_>>();
        assert_eq!(read.len(), 1, "{perms:?}");
        assert_eq!(read[0].fields, json!([FIELD_NAME]));
    }

    async fn clear_auth_users_registry(db: &dyn crate::db::Database) -> Result<(), crate::Error> {
        db.execute(
            "DELETE FROM metadata_permissions \
             WHERE resource_id IN (SELECT id FROM metadata_resources WHERE name = $1)",
            &[json!(RESOURCE_NAME)],
        )
        .await?;
        db.execute(
            "DELETE FROM metadata_resource_fields \
             WHERE resource_id IN (SELECT id FROM metadata_resources WHERE name = $1)",
            &[json!(RESOURCE_NAME)],
        )
        .await?;
        db.execute(
            "DELETE FROM metadata_resources WHERE name = $1",
            &[json!(RESOURCE_NAME)],
        )
        .await?;
        for field_name in [FIELD_NAME, FIELD_EMAIL] {
            db.execute(
                "DELETE FROM metadata_fields f \
                 WHERE f.name = $1 \
                   AND NOT EXISTS ( \
                       SELECT 1 FROM metadata_resource_fields rf WHERE rf.field_id = f.id \
                   )",
                &[json!(field_name)],
            )
            .await?;
        }
        Ok(())
    }
}
