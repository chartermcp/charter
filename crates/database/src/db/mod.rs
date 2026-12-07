//! Data-access layer: the [`Database`] port and its sqlx Postgres
//! backend. Connection settings are passed in as [`ConnectOptions`]; nothing
//! here reads the environment.
//!
//! **Known telemetry gap**: `db::queue::{Jobs, Batches}` holds its own
//! `PgPool` and calls `sqlx` directly, bypassing the [`Database`] port, so
//! those queries emit no `db.*`/`charter.db.*` telemetry — routing them
//! through the port needs transaction support for `FOR UPDATE SKIP LOCKED`
//! claiming. Tracked as a consistency follow-up in `docs/architecture.md`
//! (Unit of work / queue via `Database`).

mod database;
mod error;
mod list_query;
mod name;
mod record;

pub use database::{Database, DatabaseExt, Transaction, TransactionExt};
pub use error::{DatabaseError, DatabaseResult};
pub use list_query::{
    DbColumn, DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbInclude, DbListQuery, DbRead, DbRefTableSubquery,
    DbRelationMembership, DbSort, FieldKind, MAX_LIKE_PATTERN_LEN, MAX_LIKE_WILDCARDS, escape_like_pattern,
    is_safe_field_name, is_timestamp_literal, validate_like_pattern,
};
pub use name::safe_table_name;
pub use record::{ReadPage, ReadRow, Record};

mod postgres;
pub use postgres::Postgres;

pub mod auth;
mod fields;
mod imports;
mod manager;
pub mod orgs;
mod permissions;
mod query;
pub mod queue;
mod relation_support;
mod resource_fields;
mod resources;
mod schema;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod webhooks;

pub use crate::ledger::{
    AppendRecord, AuditSubject, Entity, Ledger, LedgerFilter, LedgerRecord, PostgresLedger, ledger_for_pool,
};
pub use crate::{
    AUTH_USERS_RESOURCE, ConnectOptions, DEFAULT_MAX_CONNECTIONS, Error, Pool, RELATION_JUNCTION_PREFIX,
    RESERVED_TABLE_PREFIX, Result, STANDARD_COLUMNS, connect, is_auth_users_resource,
};
pub use fields::{Cardinality, CreateField, FieldRow, Fields, OnDelete, RelationConfig, UpdateField};
pub use imports::{
    CreateCsvImport, CreateCsvImportRow, CsvImportRow, CsvImportRowStatus, CsvImportRowUpdate, CsvImportRows,
    CsvImportRowsFilter, CsvImportRun, CsvImportStatus, CsvImports,
};
pub use manager::{Manager, SchemaManager, needs_data_key_index, schema_manager};
pub(crate) use manager::{create_table_sql, data_gin_index_sql, data_key_index_sql};
pub use orgs::{
    CreateInvitation, CreateMember, CreateOrganization, CreateSsoProvider, InvitationRow, Invitations, MemberRow,
    Members, OrgRole, OrganizationRow, Organizations, SsoProviderRow, SsoProviders, UpdateOrganization,
};
pub use permissions::{CreatePermission, PermissionRow, Permissions, PermissionsFilter, UpdatePermission};
pub use queue::{BatchRow, Batches, BatchesStore, ClaimedJob, CreateBatch, EnqueueJob, JobRow, JobStore, Jobs};
pub use relation_support::{
    inverse_fk_field, junction_fk_keys, junction_source_key, junction_table_name, junction_target_key,
    relation_needs_data_key_index, self_edge_ordered_ids,
};
pub use resource_fields::{
    AttachField, ResourceField, ResourceFieldRow, ResourceFields, ResourceFieldsFilter, UpdateResourceField,
};
pub use resources::{CreateResource, ResourceRow, ResourceWithRelations, Resources, UpdateResource};
pub use schema::{MIGRATOR, MigrationStatus, drop_schema, migrate, migration_status, reset_schema};
pub use webhooks::{CreateWebhook, UpdateWebhook, WebhookRow, Webhooks};

use std::sync::Arc;

/// Build a [`Database`] for `pool`.
#[must_use]
pub fn database_for_pool(pool: &Pool, telemetry: otel::Handle) -> Arc<dyn Database> {
    Arc::new(Postgres::new(pool.as_postgres().clone()).with_telemetry(telemetry))
}
