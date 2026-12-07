use super::{checks, csv_staging, relations, sideload, validate};

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::csv::{preview, validate_rows};
use crate::db::{
    AppendRecord, CsvImportRows, CsvImports, Database, DatabaseError, DbFilter, DbRead, Entity, ReadRow, Record,
    ResourceField, Resources,
};
use crate::jobs::{Queue, QueueExt};
use crate::ledger::Ledger;
use crate::v1::actor::Actor;
use crate::v1::context::{ResourceContext, RowScope};
use crate::v1::hooks::{LifecycleBroadcast, LifecycleNotice, WebhookDispatch};
use crate::v1::import_batch::{ImportBatchJob, MAX_IMPORT_ROWS, ROWS_PER_JOB};
use crate::v1::lifecycle::{LifecycleEvent, RecordVerb};
use crate::v1::list_query::ListOptions;
use charter_csv::{ParsedCsv, PreviewReport, RowErrors};
use kernel::validation::{DbFailure, FieldError, OwnedDbFailure, ParamError, ValidationErrors, codes};

const fn exceeds_max_import_rows(count: usize) -> bool {
    count > MAX_IMPORT_ROWS
}

/// The SQL predicates bounding what this caller may touch, or `None` when the
/// scope can never be satisfied and no row qualifies.
fn scope_of(ctx: &ResourceContext) -> Option<&[DbFilter]> {
    match &ctx.row_scope {
        RowScope::AllowAll => Some(&[]),
        RowScope::MatchNone => None,
        RowScope::Filters(filters) => Some(filters.as_slice()),
    }
}

/// The 422 a write earns when the row it would leave behind falls outside the
/// caller's own scope — i.e. it would immediately become invisible to them.
///
/// `row` is the 1-based position in a multi-row upload, so an operator can find
/// the offending line without bisecting the file; `None` for a single-row write,
/// where there is nothing to point at.
fn scope_violation_in(role: &str, row: Option<usize>) -> ServiceError {
    let message = row.map_or_else(
        || {
            format!(
                "the resulting record would not be visible to role `{role}`, \
                 which may only write records inside its own row scope"
            )
        },
        |row| {
            format!(
                "row {row} would not be visible to role `{role}`, which may only write \
                 records inside its own row scope"
            )
        },
    );
    ServiceError::Validation(ValidationErrors {
        errors: vec![FieldError {
            field: "/data/attributes".to_owned(),
            code: codes::SCOPE_VIOLATION,
            message,
        }],
    })
}

/// Generic service backing `/v1/{resource}` CRUD + `/import`.
#[derive(Clone)]
pub struct ResourceService {
    pub db: Arc<dyn Database>,
    pub ledger: Arc<dyn Ledger>,
    pub queue: Arc<dyn Queue>,
    /// Fans record mutations out to matching webhooks.
    pub webhooks: Arc<dyn WebhookDispatch>,
    /// Process-local fan-out for Server-Sent Events on resource GETs.
    pub broadcast: Arc<dyn LifecycleBroadcast>,
    pub resources: Resources,
    pub csv_imports: CsvImports,
    pub csv_import_rows: CsvImportRows,
}

/// Domain errors surfaced by the data-plane service; `charter_http::handlers::records`
/// maps each variant to a JSON:API error response.
#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    /// Query-string / include parse failures → 400 `from_param_errors`.
    #[error("request parameters failed validation")]
    BadParams(Vec<ParamError>),
    #[error(transparent)]
    Validation(#[from] ValidationErrors),
    /// `data.type` disagreed with the path resource → 409 `type_mismatch`.
    #[error("`data.type` must be `{resource}`")]
    TypeMismatch { resource: String },
    /// Caller is authenticated but must not perform this read (e.g. listing
    /// built-in `auth_users`).
    #[error("{detail}")]
    Forbidden { detail: &'static str },
    /// Row missing, soft-deleted, or filtered out by the permission's
    /// row-filter → 404 (never 403, to avoid leaking existence).
    #[error("record not found")]
    NotFound,
    /// The resource's table is gone (`42P01`) while this process still has it
    /// cached — same 404 a restart returns when the registry row is absent.
    #[error("resource `{resource}` does not exist")]
    ResourceMissing { resource: String },
    /// `onDelete=restrict` and live child rows still point at this record → 409.
    #[error("cannot delete `{parent_resource}` while `{child_resource}` rows reference it via `{child_field}`")]
    DeleteRestricted {
        parent_resource: String,
        child_resource: String,
        child_field: String,
    },
    /// Cascade would soft-delete more dependents than the fan-out cap → 409.
    #[error("delete cascade would soft-delete more than {limit} related rows")]
    CascadeLimit { limit: usize },
    #[error("one or more CSV rows failed validation")]
    RowValidation(RowErrors),
    #[error("CSV must contain at least one data row")]
    EmptyCsv,
    #[error("CSV exceeds maximum row count")]
    TooManyRows,
    /// A constraint on the resource's table refused the write. Already stripped
    /// of the raw Postgres detail, which names the conflicting column values.
    #[error("the write violated a database constraint")]
    Db(OwnedDbFailure),
    #[error("{detail}")]
    Internal { detail: &'static str },
}

/// The JSON:API `data` envelope for a write (`create`/`replace`/`update`),
/// owned so `attributes`/`envelope_extras` can be projected into the stored
/// row without cloning every value.
pub struct WriteEnvelope {
    pub type_name: Option<String>,
    pub attributes: Map<String, Value>,
    pub envelope_extras: Map<String, Value>,
}

/// A list (`index`) result: projected `data`, deduped `included` resources,
/// and pagination inputs for the meta block.
pub struct ListResult {
    pub data: Vec<Value>,
    pub included: Vec<Value>,
    pub limit: i64,
    pub offset: i64,
    pub total: i64,
}

/// A single-record read (`show`): the projected resource object plus any
/// sideloaded `included` resources.
pub struct ShowResult {
    pub data: Value,
    pub included: Vec<Value>,
}

/// The built JSON:API `data` object for a mutation (`create`/`replace`/`update`).
pub struct MutationResult {
    pub data: Value,
}

impl ResourceService {
    pub fn new(
        db: Arc<dyn Database>,
        ledger: Arc<dyn Ledger>,
        queue: Arc<dyn Queue>,
        webhooks: Arc<dyn WebhookDispatch>,
        broadcast: Arc<dyn LifecycleBroadcast>,
    ) -> Self {
        let resources = Resources::new(Arc::clone(&db));
        let csv_imports = CsvImports::new(Arc::clone(&db));
        let csv_import_rows = CsvImportRows::new(Arc::clone(&db));
        Self {
            db,
            ledger,
            queue,
            webhooks,
            broadcast,
            resources,
            csv_imports,
            csv_import_rows,
        }
    }

    /// List records as a JSON:API collection, projecting attributes to the
    /// role-allowed fields (narrowed by `?fields=` when present) and scoping
    /// rows to the permission's `filters` (e.g. "only rows you own").
    pub async fn index(
        &self,
        ctx: &ResourceContext,
        actor: Option<&Actor>,
        opts: &ListOptions,
    ) -> Result<ListResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        // Never expose a bulk directory of signed-up accounts over /v1 or MCP.
        if crate::registry::auth_users::is_auth_users(resource_name) {
            return Err(ServiceError::Forbidden {
                detail: "listing auth_users is not allowed; fetch by id or use ?include=",
            });
        }
        let attribute_fields = select_attribute_fields(&ctx.allowed_fields, opts.select.as_deref());

        let mut db_opts = opts.to_db();
        // A scope nothing can satisfy short-circuits rather than issuing a
        // query that would return the same empty result anyway.
        let Some(scope) = scope_of(ctx) else {
            return Ok(ListResult {
                data: vec![],
                included: vec![],
                limit: opts.limit,
                offset: opts.offset,
                total: 0,
            });
        };
        db_opts.filters.extend_from_slice(scope);

        let planned = self.plan_includes(ctx, actor, opts).await?;
        let read = DbRead {
            filters: db_opts.filters,
            sort: db_opts.sort,
            limit: db_opts.limit,
            offset: db_opts.offset,
            fields: field_names(&attribute_fields),
            includes: sideload::join_list(&planned),
            id: None,
            with_total: true,
        };
        let mut page = self
            .db
            .read(resource_name, &read)
            .await
            .map_err(|err| map_query_error(&err, resource_name, "failed to list records"))?;
        sideload::materialize_includes(self, resource_name, &mut page.rows, &planned)
            .await
            .map_err(|err| match err {
                sideload::SideloadError::BadRequest(errors) => ServiceError::BadParams(errors),
                sideload::SideloadError::Internal(detail) => {
                    tracing::error!(detail = %detail, "include materialize failed");
                    ServiceError::Internal {
                        detail: "failed to resolve includes",
                    }
                }
            })?;
        self.hydrate_virtual_relation_attrs(resource_name, &mut page.rows, &attribute_fields, actor, &ctx.role)
            .await?;
        let sideload = sideload::assemble(&page.rows, &planned);
        let data: Vec<Value> = page
            .rows
            .into_iter()
            .map(|row| build_object(resource_name, row.record, &attribute_fields, &sideload.by_parent))
            .collect();

        Ok(ListResult {
            data,
            included: sideload.included,
            limit: opts.limit,
            offset: opts.offset,
            total: page.total,
        })
    }

    /// Fetch a single record as a JSON:API resource object, projected to the
    /// caller-allowed fields (narrowed by `?fields=` when present), with any
    /// requested `?include=` sideloads. A row the permission's `filters` reject
    /// is reported as `NotFound`, same as a missing id, so existence isn't leaked.
    pub async fn show(
        &self,
        ctx: &ResourceContext,
        actor: Option<&Actor>,
        opts: &ListOptions,
        id: Uuid,
    ) -> Result<ShowResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        // Out of scope and absent are the same 404 here, so a caller can't
        // probe which ids exist outside their scope.
        let Some(scope) = scope_of(ctx) else {
            return Err(ServiceError::NotFound);
        };
        let attribute_fields = select_attribute_fields(&ctx.allowed_fields, opts.select.as_deref());
        let planned = self.plan_includes(ctx, actor, opts).await?;
        let mut filters = scope.to_vec();
        filters.extend(opts.filters.iter().cloned());
        let read = DbRead {
            filters,
            sort: opts.sort.clone(),
            limit: 1,
            offset: 0,
            fields: field_names(&attribute_fields),
            includes: sideload::join_list(&planned),
            id: Some(id),
            with_total: false,
        };
        let mut page = match self.db.read(resource_name, &read).await {
            Ok(page) => page,
            Err(err) => return Err(map_query_error(&err, resource_name, "failed to get record")),
        };
        sideload::materialize_includes(self, resource_name, &mut page.rows, &planned)
            .await
            .map_err(|err| match err {
                sideload::SideloadError::BadRequest(errors) => ServiceError::BadParams(errors),
                sideload::SideloadError::Internal(detail) => {
                    tracing::error!(detail = %detail, "include materialize failed");
                    ServiceError::Internal {
                        detail: "failed to resolve includes",
                    }
                }
            })?;
        self.hydrate_virtual_relation_attrs(resource_name, &mut page.rows, &attribute_fields, actor, &ctx.role)
            .await?;
        let Some(row) = page.rows.into_iter().next() else {
            return Err(ServiceError::NotFound);
        };
        let sideload = sideload::assemble(std::slice::from_ref(&row), &planned);
        let data = build_object(resource_name, row.record, &attribute_fields, &sideload.by_parent);
        Ok(ShowResult {
            data,
            included: sideload.included,
        })
    }

    /// Attribute image for webhook / SSE `before` / `after`: JSON `data` plus
    /// system columns and hydrated to-many id arrays, so list filters that
    /// target `created_at` or relation membership can match lifecycle events.
    ///
    /// Callers must take the `before` image **before** `sync_relation_sets` so
    /// membership still reflects the pre-write junction state.
    ///
    /// Membership is stamped from junction facts without the writer's related
    /// Read scope: a role that can update the parent but cannot read the
    /// related resource (Pocket `parser`) must still emit the real to-many ids.
    async fn lifecycle_image(
        &self,
        resource_name: &str,
        ctx: &ResourceContext,
        _actor: Option<&Actor>,
        record: Record,
    ) -> Value {
        let hydrate_fields = self.lifecycle_relation_fields(ctx).await;
        let mut rows = [ReadRow {
            record,
            included: Vec::new(),
        }];
        if let Err(err) = self
            .hydrate_lifecycle_relation_attrs(resource_name, &mut rows, &hydrate_fields)
            .await
        {
            tracing::warn!(
                error = %err,
                resource = resource_name,
                "lifecycle image: relation hydrate failed; emitting system columns only"
            );
        }
        let [row] = rows;
        stamp_lifecycle_system_columns(row.record)
    }

    /// Fields used to hydrate lifecycle images. Prefer every binding on the
    /// resource so a write-scoped context (e.g. parser without `tags`) still
    /// stamps to-many ids SSE subscribers filter on.
    async fn lifecycle_relation_fields(&self, ctx: &ResourceContext) -> Vec<ResourceField> {
        let listed = crate::db::ResourceFields::new(Arc::clone(&self.db))
            .list(crate::db::ResourceFieldsFilter {
                resource_id: Some(ctx.resource.id),
            })
            .await;
        match listed {
            Ok(fields) if !fields.is_empty() => fields,
            Ok(_) => ctx.allowed_fields.clone(),
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    resource = %ctx.resource.name,
                    "lifecycle image: binding list failed; falling back to allowed_fields"
                );
                ctx.allowed_fields.clone()
            }
        }
    }

    /// Hydrate to-many id arrays for lifecycle images without related-resource
    /// Read authorization. GET responses still use [`Self::hydrate_virtual_relation_attrs`].
    async fn hydrate_lifecycle_relation_attrs(
        &self,
        resource_name: &str,
        rows: &mut [ReadRow],
        attribute_fields: &[ResourceField],
    ) -> Result<(), ServiceError> {
        let virtual_fields: Vec<&ResourceField> = attribute_fields
            .iter()
            .filter(|f| f.relation().is_some_and(|rel| rel.cardinality.is_to_many()))
            .collect();
        if virtual_fields.is_empty() {
            return Ok(());
        }
        for row in rows.iter_mut() {
            let mut data = match &row.record.data {
                Value::Object(map) => map.clone(),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => Map::new(),
            };
            for field in &virtual_fields {
                let (blocked, scope) = relations::lifecycle_membership_access();
                let ids = relations::related_ids_for_field(
                    self.db.as_ref(),
                    &self.resources,
                    resource_name,
                    row.record.id,
                    field,
                    scope,
                    blocked,
                )
                .await
                .map_err(|detail| {
                    tracing::error!(
                        detail = %detail,
                        field = %field.name,
                        "lifecycle hydrate relation ids"
                    );
                    ServiceError::Internal {
                        detail: "failed to load related ids",
                    }
                })?;
                let values: Vec<Value> = ids.into_iter().map(|id| Value::String(id.to_string())).collect();
                data.insert(field.name.clone(), Value::Array(values));
            }
            row.record.data = Value::Object(data);
        }
        Ok(())
    }

    /// Fill one-to-many / many-to-many attribute arrays so GET matches write shape.
    async fn hydrate_virtual_relation_attrs(
        &self,
        resource_name: &str,
        rows: &mut [ReadRow],
        attribute_fields: &[ResourceField],
        actor: Option<&Actor>,
        role: &str,
    ) -> Result<(), ServiceError> {
        let virtual_fields: Vec<&ResourceField> = attribute_fields
            .iter()
            .filter(|f| f.relation().is_some_and(|rel| rel.cardinality.is_to_many()))
            .collect();
        if virtual_fields.is_empty() {
            return Ok(());
        }
        for row in rows.iter_mut() {
            let mut data = match &row.record.data {
                Value::Object(map) => map.clone(),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => Map::new(),
            };
            for field in &virtual_fields {
                let Some(rel) = field.relation() else {
                    continue;
                };
                let (blocked, scope) = relations::related_read_scope(&self.resources, &rel.resource, role, actor)
                    .await
                    .map_err(|detail| {
                        tracing::error!(detail = %detail, field = %field.name, "hydrate scope");
                        ServiceError::Internal {
                            detail: "failed to load related ids",
                        }
                    })?;
                let ids = relations::related_ids_for_field(
                    self.db.as_ref(),
                    &self.resources,
                    resource_name,
                    row.record.id,
                    field,
                    &scope,
                    blocked,
                )
                .await
                .map_err(|detail| {
                    tracing::error!(detail = %detail, field = %field.name, "hydrate relation ids");
                    ServiceError::Internal {
                        detail: "failed to load related ids",
                    }
                })?;
                let values: Vec<Value> = ids.into_iter().map(|id| Value::String(id.to_string())).collect();
                data.insert(field.name.clone(), Value::Array(values));
            }
            row.record.data = Value::Object(data);
        }
        Ok(())
    }

    async fn plan_includes(
        &self,
        ctx: &ResourceContext,
        actor: Option<&Actor>,
        opts: &ListOptions,
    ) -> Result<Vec<sideload::PlannedInclude>, ServiceError> {
        // Plan even when the page may be empty so a bad include is a 400
        // rather than a silent empty list.
        match sideload::plan(self, ctx, actor, &opts.include, &ctx.role).await {
            Ok(planned) => Ok(planned),
            Err(sideload::SideloadError::BadRequest(errors)) => Err(ServiceError::BadParams(errors)),
            Err(sideload::SideloadError::Internal(detail)) => {
                tracing::error!(detail = %detail, "include plan failed");
                Err(ServiceError::Internal {
                    detail: "failed to resolve includes",
                })
            }
        }
    }

    /// Create a record: validate `data.type`, project + validate attributes
    /// against the role-allowed fields, insert, and audit.
    pub async fn create(
        &self,
        ctx: &ResourceContext,
        actor: Option<&Actor>,
        envelope: WriteEnvelope,
    ) -> Result<MutationResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        let WriteEnvelope {
            type_name,
            attributes,
            envelope_extras,
        } = envelope;

        check_type(type_name.as_deref(), resource_name)?;

        // `eq` checks stamp claim/literal values after projection; treat those
        // fields as optional here so omitting them is not a 422.
        let server_filled = checks::eq_check_fields(ctx.checks.as_ref());
        let mut projected =
            validate::project_and_validate(attributes, &envelope_extras, &ctx.allowed_fields, &server_filled)
                .map_err(ServiceError::Validation)?;
        // `defaultValue` is a server stamp for the resource binding, not a
        // client write. Apply it for fields outside the create allow-list too
        // (e.g. parse_status=pending when users cannot set that field).
        let all_fields = self.lifecycle_relation_fields(ctx).await;
        crate::registry::values::apply_defaults(&all_fields, &mut projected);
        checks::apply_checks(&mut projected, ctx.checks.as_ref(), actor, None).map_err(ServiceError::Validation)?;
        relations::ensure_relations(self.db.as_ref(), &ctx.allowed_fields, &projected)
            .await
            .map_err(ServiceError::Validation)?;
        let virtuals =
            crate::registry::relation_provision::split_virtual_relations(&ctx.allowed_fields, &mut projected);

        let candidate = Value::Object(projected);
        self.reject_out_of_scope(ctx, std::slice::from_ref(&candidate)).await?;

        match self.db.insert(resource_name, &candidate).await {
            Ok(record) => {
                relations::sync_relation_sets(
                    self.db.as_ref(),
                    &self.resources,
                    resource_name,
                    record.id,
                    &ctx.allowed_fields,
                    &virtuals,
                    actor,
                )
                .await
                .map_err(ServiceError::Validation)?;
                let after = self.lifecycle_image(resource_name, ctx, actor, record.clone()).await;
                self.record_mutation(
                    RecordVerb::Created,
                    actor,
                    Entity {
                        kind: resource_name.to_owned(),
                        id: record.id.to_string(),
                        label: None,
                    },
                    None,
                    Some(after),
                )
                .await;
                let data = self.response_with_relations(resource_name, ctx, actor, record).await?;
                Ok(MutationResult { data })
            }
            Err(err) => Err(map_write_error(&err, resource_name, "failed to create record")),
        }
    }

    /// PUT replaces this role's writable attributes after checking the
    /// permission row-filter. Keys outside `allowed_fields` stay on the
    /// stored blob; writable keys omitted from the body are dropped
    /// (replace semantics).
    pub async fn replace(
        &self,
        ctx: &ResourceContext,
        actor: Option<&Actor>,
        id: Uuid,
        envelope: WriteEnvelope,
    ) -> Result<MutationResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        let WriteEnvelope {
            type_name,
            attributes,
            envelope_extras,
        } = envelope;

        check_type(type_name.as_deref(), resource_name)?;

        // Check row-ownership before spending validation cycles on the body.
        let existing = self.load_writable_row(ctx, id).await?;

        let server_filled = checks::eq_check_fields(ctx.checks.as_ref());
        let projected =
            validate::project_and_validate(attributes, &envelope_extras, &ctx.allowed_fields, &server_filled)
                .map_err(ServiceError::Validation)?;

        let mut merged = if let Value::Object(map) = existing.data.clone() {
            map
        } else {
            Map::new()
        };
        for field in &ctx.allowed_fields {
            merged.remove(&field.name);
        }
        merged.extend(projected);
        crate::registry::values::apply_generated(&ctx.allowed_fields, &mut merged);
        checks::apply_checks(&mut merged, ctx.checks.as_ref(), actor, None).map_err(ServiceError::Validation)?;
        relations::ensure_relations(self.db.as_ref(), &ctx.allowed_fields, &merged)
            .await
            .map_err(ServiceError::Validation)?;
        let mut virtuals =
            crate::registry::relation_provision::split_virtual_relations(&ctx.allowed_fields, &mut merged);
        // Replace clears to-many sets omitted from the body.
        for field in &ctx.allowed_fields {
            if field.relation().is_some_and(|rel| rel.cardinality.is_to_many()) && !virtuals.contains_key(&field.name) {
                virtuals.insert(field.name.clone(), Value::Array(Vec::new()));
            }
        }

        // The pre-image was already in scope (`load_writable_row`); this stops
        // the write moving the row *out* of it.
        let candidate = Value::Object(merged);
        let scope_check = with_system_columns_for_scope(&candidate, &existing);
        self.reject_out_of_scope(ctx, std::slice::from_ref(&scope_check))
            .await?;
        let scope = scope_of(ctx).ok_or(ServiceError::NotFound)?;

        // Capture membership before junction sync rewrites edges.
        let before = self.lifecycle_image(resource_name, ctx, actor, existing.clone()).await;

        match self.db.update(resource_name, existing.id, &candidate, scope).await {
            Ok(Some(record)) => {
                relations::sync_relation_sets(
                    self.db.as_ref(),
                    &self.resources,
                    resource_name,
                    record.id,
                    &ctx.allowed_fields,
                    &virtuals,
                    actor,
                )
                .await
                .map_err(ServiceError::Validation)?;
                let after = self.lifecycle_image(resource_name, ctx, actor, record.clone()).await;
                self.record_mutation(
                    RecordVerb::Replaced,
                    actor,
                    Entity {
                        kind: resource_name.to_owned(),
                        id: record.id.to_string(),
                        label: None,
                    },
                    Some(before),
                    Some(after),
                )
                .await;
                let data = self.response_with_relations(resource_name, ctx, actor, record).await?;
                Ok(MutationResult { data })
            }
            Ok(None) => Err(ServiceError::NotFound),
            Err(err) => Err(map_write_error(&err, resource_name, "failed to replace record")),
        }
    }

    /// Partial update: only supplied attributes are validated and shallow-
    /// merged over the existing row's `data`; absent fields are preserved.
    pub async fn update(
        &self,
        ctx: &ResourceContext,
        actor: Option<&Actor>,
        id: Uuid,
        envelope: WriteEnvelope,
    ) -> Result<MutationResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        let WriteEnvelope {
            type_name,
            attributes,
            envelope_extras,
        } = envelope;

        check_type(type_name.as_deref(), resource_name)?;

        let existing = self.load_writable_row(ctx, id).await?;

        let projected = validate::project_partial(attributes, &envelope_extras, &ctx.allowed_fields)
            .map_err(ServiceError::Validation)?;
        let written: HashSet<String> = projected.keys().cloned().collect();

        let mut merged = if let Value::Object(map) = existing.data.clone() {
            map
        } else {
            Map::new()
        };
        merged.extend(projected);
        crate::registry::values::apply_generated(&ctx.allowed_fields, &mut merged);
        // Re-stamp ownership on every patch, not just on create: a partial
        // update must not be a way to drift a checked field off its
        // server-injected value.
        checks::apply_checks(&mut merged, ctx.checks.as_ref(), actor, Some(&written))
            .map_err(ServiceError::Validation)?;
        relations::ensure_relations(self.db.as_ref(), &ctx.allowed_fields, &merged)
            .await
            .map_err(ServiceError::Validation)?;
        let virtuals = crate::registry::relation_provision::split_virtual_relations(&ctx.allowed_fields, &mut merged);

        let candidate = Value::Object(merged);
        let scope_check = with_system_columns_for_scope(&candidate, &existing);
        self.reject_out_of_scope(ctx, std::slice::from_ref(&scope_check))
            .await?;
        let scope = scope_of(ctx).ok_or(ServiceError::NotFound)?;
        // Capture membership before junction sync rewrites edges.
        let before = self.lifecycle_image(resource_name, ctx, actor, existing.clone()).await;

        match self.db.update(resource_name, existing.id, &candidate, scope).await {
            Ok(Some(record)) => {
                relations::sync_relation_sets(
                    self.db.as_ref(),
                    &self.resources,
                    resource_name,
                    record.id,
                    &ctx.allowed_fields,
                    &virtuals,
                    actor,
                )
                .await
                .map_err(ServiceError::Validation)?;
                let after = self.lifecycle_image(resource_name, ctx, actor, record.clone()).await;
                self.record_mutation(
                    RecordVerb::Updated,
                    actor,
                    Entity {
                        kind: resource_name.to_owned(),
                        id: record.id.to_string(),
                        label: None,
                    },
                    Some(before),
                    Some(after),
                )
                .await;
                let data = self.response_with_relations(resource_name, ctx, actor, record).await?;
                Ok(MutationResult { data })
            }
            Ok(None) => Err(ServiceError::NotFound),
            Err(err) => Err(map_write_error(&err, resource_name, "failed to update record")),
        }
    }

    /// Soft-delete a record (sets `deleted_at`). Rows the caller can't see
    /// yield `NotFound` — never 403 — to avoid leaking row existence.
    ///
    /// Inbound many-to-one / one-to-one relations default to
    /// `onDelete=cascade`: matching child rows soft-delete in the same
    /// transaction and each gets a ledger entry. `restrict` refuses the
    /// delete with [`ServiceError::DeleteRestricted`]; `none` leaves children
    /// alone. The parent delete is the authorization for cascaded children.
    pub async fn destroy(&self, ctx: &ResourceContext, actor: Option<&Actor>, id: Uuid) -> Result<(), ServiceError> {
        let resource_name = ctx.resource.name.as_str();

        let existing = self.load_writable_row(ctx, id).await?;
        let scope = scope_of(ctx).ok_or(ServiceError::NotFound)?;
        // Hydrate before soft-delete so junction membership is still readable.
        let before = self.lifecycle_image(resource_name, ctx, actor, existing.clone()).await;

        match relations::soft_delete_with_on_delete(self.db.as_ref(), resource_name, existing.id, scope).await {
            Ok((true, cascade)) => {
                for victim in cascade {
                    self.record_mutation(
                        RecordVerb::Deleted,
                        actor,
                        Entity {
                            kind: victim.resource,
                            id: victim.record.id.to_string(),
                            label: None,
                        },
                        Some(stamp_lifecycle_system_columns(victim.record)),
                        None,
                    )
                    .await;
                }
                self.record_mutation(
                    RecordVerb::Deleted,
                    actor,
                    Entity {
                        kind: resource_name.to_owned(),
                        id: existing.id.to_string(),
                        label: None,
                    },
                    Some(before),
                    None,
                )
                .await;
                Ok(())
            }
            // Another request deleted the row between load and lock.
            Ok((false, _)) => Err(ServiceError::NotFound),
            Err(relations::OnDeletePlanError::Restricted {
                parent_resource,
                child_resource,
                child_field,
            }) => Err(ServiceError::DeleteRestricted {
                parent_resource,
                child_resource,
                child_field,
            }),
            Err(relations::OnDeletePlanError::FanoutLimit { limit }) => Err(ServiceError::CascadeLimit { limit }),
            Err(relations::OnDeletePlanError::Internal { detail }) => {
                tracing::error!(error = %detail, resource = %resource_name, %id, "delete failed");
                Err(ServiceError::Internal {
                    detail: "failed to delete record",
                })
            }
        }
    }

    /// Load the row the caller's own row scope lets it reach. Missing and
    /// out-of-scope are both 404 — "exists but you can't touch it" is an info
    /// leak — so a caller can't probe which ids exist outside their scope.
    async fn load_writable_row(&self, ctx: &ResourceContext, id: Uuid) -> Result<Record, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        let Some(scope) = scope_of(ctx) else {
            return Err(ServiceError::NotFound);
        };
        match self.db.get(resource_name, id, scope).await {
            Ok(Some(row)) => Ok(row),
            Ok(None) => Err(ServiceError::NotFound),
            Err(err) => Err(map_query_error(&err, resource_name, "failed to load record")),
        }
    }

    /// Refuse the whole write unless every candidate blob would still be inside
    /// the caller's row scope once stored. Checked before anything is written,
    /// so a rejected write leaves no trace.
    ///
    /// One statement for the whole batch, because an import may carry fifty
    /// thousand rows and a round trip each would dominate the request.
    async fn reject_out_of_scope(&self, ctx: &ResourceContext, candidates: &[Value]) -> Result<(), ServiceError> {
        let Some(scope) = scope_of(ctx) else {
            return Err(scope_violation_in(&ctx.role, None));
        };
        if scope.is_empty() {
            return Ok(());
        }
        let rejected = self
            .db
            .scope_rejects_any(candidates, scope)
            .await
            .map_err(|err| map_query_error(&err, &ctx.resource.name, "failed to check record scope"))?;
        match rejected {
            // A single-row write has no row number worth quoting back.
            Some(index) if candidates.len() > 1 => Err(scope_violation_in(&ctx.role, Some(index + 1))),
            Some(_) => Err(scope_violation_in(&ctx.role, None)),
            None => Ok(()),
        }
    }

    /// Append a best-effort audit record; ledger failures are logged and
    /// swallowed so they never turn a successful write into an error.
    async fn audit(&self, action: String, subject: Option<Entity>, object: Entity, data: Value) {
        let rec = AppendRecord {
            action: action.clone(),
            subject,
            object: Some(object),
            data: Some(data),
            ..Default::default()
        };
        if let Err(err) = self.ledger.append(rec).await {
            tracing::warn!(error = %err, action, "ledger append failed");
        }
    }

    /// Fan a successful mutation out to the audit ledger and matching webhooks
    /// under one shared [`LifecycleEvent`] name.
    async fn record_mutation(
        &self,
        verb: RecordVerb,
        actor: Option<&Actor>,
        entity: Entity,
        before: Option<Value>,
        after: Option<Value>,
    ) {
        let lifecycle = LifecycleEvent::new(entity.kind.clone(), verb);
        let event = lifecycle.as_str();
        self.audit(
            event.clone(),
            actor.map(user_subject),
            entity.clone(),
            match (&before, &after) {
                (Some(before), Some(after)) => json!({ "before": before, "after": after }),
                (Some(before), None) => json!({ "before": before }),
                (None, Some(after)) => json!({ "after": after }),
                (None, None) => json!({}),
            },
        )
        .await;
        let actor_payload = actor.map(|p| {
            json!({
                "userId": p.user_id.to_string(),
                "role": p.role,
            })
        });
        let trace = self.webhooks.trace_context().map(|t| {
            json!({
                "traceId": t.trace_id(),
                "spanId": t.span_id(),
                "traceparent": t.traceparent,
            })
        });
        let payload = json!({
            "event": event,
            "resource": entity.kind,
            "id": entity.id,
            "before": before,
            "after": after,
            "actor": actor_payload,
            "trace": trace,
        });
        if let Ok(record_id) = Uuid::parse_str(&entity.id) {
            self.broadcast.publish(LifecycleNotice {
                event: lifecycle.clone(),
                record_id,
                payload: payload.clone(),
            });
        }
        self.webhooks.dispatch_event(&lifecycle, payload).await;
    }

    /// Synchronously analyze the uploaded CSV against the role-visible schema
    /// and return a structured preview report.
    #[expect(clippy::unused_self)]
    pub fn import_preview(&self, ctx: &ResourceContext, parsed: &ParsedCsv) -> PreviewReport {
        let server_filled = checks::eq_check_fields(ctx.checks.as_ref());
        let preview_fields = fields_with_eq_checks_optional(&ctx.allowed_fields, &server_filled);
        preview(parsed, &preview_fields)
    }

    /// Strictly validate every CSV row, stage the rows, dispatch a job batch
    /// of ≤10-row inserts, and stamp the batch id.
    pub async fn import_dispatch(
        &self,
        ctx: &ResourceContext,
        actor: Option<&Actor>,
        parsed: &ParsedCsv,
        created_by: Option<Uuid>,
        resource_name: &str,
    ) -> Result<ImportDispatch, ServiceError> {
        // Match create: `eq` checks make those columns optional in the CSV.
        let server_filled = checks::eq_check_fields(ctx.checks.as_ref());
        let import_fields = fields_with_eq_checks_optional(&ctx.allowed_fields, &server_filled);
        let mut validated = match validate_rows(parsed, &import_fields) {
            Ok(v) => v,
            Err(errs) => return Err(ServiceError::RowValidation(errs)),
        };

        if validated.is_empty() {
            return Err(ServiceError::EmptyCsv);
        }
        if exceeds_max_import_rows(validated.len()) {
            return Err(ServiceError::TooManyRows);
        }

        // Same server-injected fields a single-row create/update would apply —
        // otherwise `checks` (e.g. `author_id: claim:id`) would be enforced on
        // every write path except the bulk one.
        for row in &mut validated {
            crate::registry::values::apply_generated(&ctx.allowed_fields, &mut row.attributes);
            checks::apply_checks(&mut row.attributes, ctx.checks.as_ref(), actor, None)
                .map_err(ServiceError::Validation)?;
            relations::ensure_relations(self.db.as_ref(), &ctx.allowed_fields, &row.attributes)
                .await
                .map_err(ServiceError::Validation)?;
        }

        // One row outside the caller's scope rejects the whole upload, before
        // anything is staged or dispatched.
        let candidates: Vec<Value> = validated
            .iter()
            .map(|row| Value::Object(row.attributes.clone()))
            .collect();
        self.reject_out_of_scope(ctx, &candidates).await?;

        let Ok(total_rows) = i32::try_from(validated.len()) else {
            return Err(ServiceError::TooManyRows);
        };

        let (import_id, row_ids) =
            csv_staging::stage_rows(self, ctx.resource.id, created_by, total_rows, validated).await?;

        // Captured once so every job in the batch links back to the request
        // that triggered the import, same as webhook dispatch.
        let trace = self.webhooks.trace_context();
        let jobs: Vec<ImportBatchJob> = row_ids
            .chunks(ROWS_PER_JOB)
            .map(|chunk| ImportBatchJob {
                import_id,
                row_ids: chunk.to_vec(),
                trace: trace.clone(),
            })
            .collect();
        let batch_count = jobs.len();

        let batch_name = format!("import:{resource_name}");
        let batch_options = json!({
            "import_id": import_id,
            "resource": resource_name,
        });

        let dispatched = match self.queue.dispatch_batch(&batch_name, jobs, batch_options).await {
            Ok(d) => d,
            Err(err) => {
                tracing::error!(error = %err, "dispatch_batch failed");
                return Err(ServiceError::Internal {
                    detail: "import failed",
                });
            }
        };

        csv_staging::stamp_batch_id(self, import_id, dispatched.batch_id).await?;

        Ok(ImportDispatch {
            import_id,
            batch_id: dispatched.batch_id,
            total_rows,
            batch_count,
            rows_per_job: ROWS_PER_JOB,
        })
    }

    /// JSON:API body for a write. To-many ids are not stored on the row, so
    /// this loads the same arrays GET would return.
    async fn response_with_relations(
        &self,
        resource_name: &str,
        ctx: &ResourceContext,
        actor: Option<&Actor>,
        record: Record,
    ) -> Result<Value, ServiceError> {
        let mut row = ReadRow {
            record,
            included: Vec::new(),
        };
        self.hydrate_virtual_relation_attrs(
            resource_name,
            std::slice::from_mut(&mut row),
            &ctx.allowed_fields,
            actor,
            &ctx.role,
        )
        .await?;
        Ok(to_resource_object(resource_name, row.record, &ctx.allowed_fields))
    }
}

/// Summary of a dispatched CSV import, rendered as the `202 Accepted` body.
pub struct ImportDispatch {
    pub import_id: Uuid,
    pub batch_id: Uuid,
    pub total_rows: i32,
    pub batch_count: usize,
    pub rows_per_job: usize,
}

/// Build a JSON:API resource object `{ type, id, attributes }` from a record
/// row, projecting `record.data` to `attribute_fields`.
pub fn to_resource_object(resource: &str, record: Record, attribute_fields: &[ResourceField]) -> Value {
    let mut source = if let Value::Object(map) = record.data {
        map
    } else {
        Map::new()
    };
    let mut attributes = Map::new();
    for field in attribute_fields {
        if let Some(v) = source.remove(&field.name) {
            attributes.insert(field.name.clone(), v);
        }
    }
    attributes.insert("created_at".into(), json!(record.created_at));
    attributes.insert("updated_at".into(), json!(record.updated_at));
    json!({
        "type": resource,
        "id": record.id.to_string(),
        "attributes": attributes,
    })
}

/// Merge row system columns into the attributes blob used for lifecycle
/// `before` / `after`, so SSE list filters on `id` / `created_at` / `updated_at`
/// see the same values GET would expose.
fn stamp_lifecycle_system_columns(record: Record) -> Value {
    let mut attrs = if let Value::Object(map) = record.data {
        map
    } else {
        Map::new()
    };
    attrs.insert("id".into(), json!(record.id.to_string()));
    attrs.insert("created_at".into(), json!(record.created_at));
    attrs.insert("updated_at".into(), json!(record.updated_at));
    Value::Object(attrs)
}

/// Copy of a write candidate with system columns stamped for the scope
/// pre-check. The stored `data` blob must not grow an `id` key, so replace /
/// patch pass this copy to [`ResourceService::reject_out_of_scope`] only.
///
/// Create / import leave `id` unset: the synthetic SQL projects NULL, so an
/// `id` + `refTable` arm fails closed while a sibling `_or` owner arm can still
/// admit the row.
fn with_system_columns_for_scope(attributes: &Value, existing: &Record) -> Value {
    let mut attrs = match attributes {
        Value::Object(map) => map.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => Map::new(),
    };
    attrs.insert("id".into(), json!(existing.id.to_string()));
    attrs.insert("created_at".into(), json!(existing.created_at.to_rfc3339()));
    attrs.insert("updated_at".into(), json!(existing.updated_at.to_rfc3339()));
    Value::Object(attrs)
}

fn build_object(
    resource_name: &str,
    record: Record,
    attribute_fields: &[ResourceField],
    by_parent: &HashMap<Uuid, Map<String, Value>>,
) -> Value {
    let id = record.id;
    let mut obj = to_resource_object(resource_name, record, attribute_fields);
    if let Some(rels) = by_parent.get(&id)
        && let Value::Object(map) = &mut obj
    {
        map.insert("relationships".to_owned(), Value::Object(rels.clone()));
    }
    obj
}

fn field_names(fields: &[ResourceField]) -> Vec<String> {
    fields
        .iter()
        .filter(|field| match field.relation() {
            Some(rel) => rel.cardinality.stores_local_fk(),
            None => true,
        })
        .map(|field| field.name.clone())
        .collect()
}

/// Narrow `allowed_fields` to those requested via `?fields=...`, preserving
/// registry order. Returns the full allowed set if no `fields` param was given.
fn select_attribute_fields<'a>(allowed: &'a [ResourceField], requested: Option<&[String]>) -> Cow<'a, [ResourceField]> {
    let Some(requested) = requested else {
        return Cow::Borrowed(allowed);
    };
    let want: HashSet<&str> = requested.iter().map(String::as_str).collect();
    Cow::Owned(
        allowed
            .iter()
            .filter(|f| want.contains(f.name.as_str()))
            .cloned()
            .collect(),
    )
}

/// Who to record against an audit entry, or nothing for an anonymous call.
/// `kind` separates a person from a machine identity.
fn user_subject(actor: &Actor) -> Entity {
    let (kind, id) = actor.identity();
    Entity {
        kind: kind.to_owned(),
        id: id.to_string(),
        label: Some(actor.label.clone()),
    }
}

/// Describe a [`DatabaseError`] for [`kernel::validation::map_db_failure`], the mapping
/// the registry plane and the import job also render through.
pub fn db_failure(err: &DatabaseError) -> DbFailure<'_> {
    match err {
        DatabaseError::UniqueViolation { constraint, detail } => DbFailure::Unique {
            constraint: constraint.as_deref(),
            detail: detail.as_deref(),
        },
        DatabaseError::ForeignKeyViolation { constraint, detail } => DbFailure::ForeignKey {
            constraint: constraint.as_deref(),
            detail: detail.as_deref(),
        },
        DatabaseError::NotNullViolation { column } => DbFailure::NotNull {
            column: column.as_deref(),
        },
        DatabaseError::CheckViolation { constraint } => DbFailure::Check {
            constraint: constraint.as_deref(),
        },
        DatabaseError::ReservedTableName(name) => DbFailure::ReservedName(name),
        DatabaseError::InvalidJsonKey(_) | DatabaseError::Backend(_) | DatabaseError::Internal(_) => {
            DbFailure::Internal
        }
    }
}

/// Classify a failed read/delete against a resource table. A dropped table
/// (`42P01`) is reported as [`ServiceError::ResourceMissing`] so a stale
/// in-process cache does not surface as a 500 after `--prune`.
fn map_query_error(err: &DatabaseError, resource: &str, context: &'static str) -> ServiceError {
    if err.is_undefined_table() {
        tracing::warn!(error = %err, resource, "{context}: relation missing");
        return ServiceError::ResourceMissing {
            resource: resource.to_owned(),
        };
    }
    tracing::error!(error = %err, resource, "{context}");
    ServiceError::Internal { detail: context }
}

/// Classify a failed write, logging the driver error here so the Postgres
/// `DETAIL` — which spells out the conflicting column values — never travels
/// any further towards the caller. A dropped table maps like a read: the
/// resource is gone, not a constraint failure.
fn map_write_error(err: &DatabaseError, resource: &str, context: &'static str) -> ServiceError {
    if err.is_undefined_table() {
        tracing::warn!(error = %err, resource, "{context}: relation missing");
        return ServiceError::ResourceMissing {
            resource: resource.to_owned(),
        };
    }
    let failure = db_failure(err);
    let code = failure.code();
    if matches!(failure, DbFailure::Internal) {
        tracing::error!(error = %err, code, "{context}");
    } else {
        tracing::warn!(error = %err, code, "{context}");
    }
    ServiceError::Db(failure.into_owned())
}

/// Type-check the `data.type` envelope against the path resource name.
/// `None` means the client omitted `type`, which is permitted.
fn check_type(type_name: Option<&str>, resource_name: &str) -> Result<(), ServiceError> {
    match type_name {
        None => Ok(()),
        Some(name) if name == resource_name => Ok(()),
        Some(_) => Err(ServiceError::TypeMismatch {
            resource: resource_name.to_owned(),
        }),
    }
}

/// Clone writable fields with `required` cleared for keys an `eq` check will
/// stamp, so CSV row validation matches create's optional-body behavior.
fn fields_with_eq_checks_optional(fields: &[ResourceField], server_filled: &HashSet<String>) -> Vec<ResourceField> {
    fields
        .iter()
        .cloned()
        .map(|mut field| {
            if server_filled.contains(&field.name) {
                field.required = false;
            }
            field
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::error::Error as StdError;
    use std::fmt;

    use chrono::{TimeZone, Utc};
    use serde_json::json;
    use sqlx::error::{DatabaseError as SqlxDatabaseError, ErrorKind};
    use uuid::Uuid;

    use super::{
        DatabaseError, MAX_IMPORT_ROWS, ServiceError, exceeds_max_import_rows, map_query_error, map_write_error,
        with_system_columns_for_scope,
    };
    use crate::db::Record;

    #[test]
    fn accepts_row_count_at_the_max() {
        assert!(!exceeds_max_import_rows(MAX_IMPORT_ROWS));
    }

    #[test]
    fn rejects_row_count_above_the_max() {
        assert!(exceeds_max_import_rows(MAX_IMPORT_ROWS + 1));
    }

    #[derive(Debug)]
    struct FakeDbError {
        code: &'static str,
        message: &'static str,
    }

    impl fmt::Display for FakeDbError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.message)
        }
    }

    impl StdError for FakeDbError {}

    impl SqlxDatabaseError for FakeDbError {
        fn message(&self) -> &str {
            self.message
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.code))
        }

        fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> ErrorKind {
            ErrorKind::Other
        }
    }

    fn undefined_table_err() -> DatabaseError {
        DatabaseError::Backend(sqlx::Error::Database(Box::new(FakeDbError {
            code: "42P01",
            message: "relation \"lists\" does not exist",
        })))
    }

    #[test]
    fn query_maps_undefined_table_to_resource_missing() {
        let err = map_query_error(&undefined_table_err(), "lists", "failed to list records");
        let ServiceError::ResourceMissing { resource } = err else {
            panic!("expected ResourceMissing, got {err:?}");
        };
        assert_eq!(resource, "lists");
    }

    #[test]
    fn query_keeps_other_failures_internal() {
        let err = map_query_error(
            &DatabaseError::Internal("boom".to_owned()),
            "lists",
            "failed to list records",
        );
        assert!(matches!(
            err,
            ServiceError::Internal {
                detail: "failed to list records"
            }
        ));
    }

    #[test]
    fn write_maps_undefined_table_to_resource_missing() {
        let err = map_write_error(&undefined_table_err(), "lists", "failed to create record");
        let ServiceError::ResourceMissing { resource } = err else {
            panic!("expected ResourceMissing, got {err:?}");
        };
        assert_eq!(resource, "lists");
    }

    #[test]
    fn scope_check_copy_stamps_system_columns_without_mutating_write_payload() {
        let id = Uuid::nil();
        let existing = Record {
            id,
            created_at: Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
            updated_at: Utc.with_ymd_and_hms(2024, 6, 1, 12, 0, 0).unwrap(),
            deleted_at: None,
            data: json!({ "name": "Groceries" }),
        };
        let candidate = json!({ "name": "Groceries", "owner_id": "owner-1" });
        let scoped = with_system_columns_for_scope(&candidate, &existing);
        assert_eq!(candidate["owner_id"], "owner-1");
        assert!(candidate.get("id").is_none(), "write payload must not gain id");
        assert_eq!(scoped["id"], id.to_string());
        assert_eq!(scoped["owner_id"], "owner-1");
        assert!(scoped.get("created_at").is_some());
        assert!(scoped.get("updated_at").is_some());
    }
}
