//! `ResourceService` — the generic, schema-driven data plane (ported from the
//! `api` crate). One service serves *every* registry-defined resource: it
//! composes the `Database` record port, the registry repositories
//! (`Resources`/`Fields`/`Permissions`) for sideload lookups, the `Ledger`
//! (audit), the `Queue` (CSV import dispatch), and the CSV staging repositories.
//!
//! The HTTP handlers in [`crate::handlers::resources`] stay thin: they extract
//! the request, parse the query string, call one of this service's methods, and
//! map the returned [`ServiceError`] / success payload to a `validation`
//! JSON:API response. All business logic — permission row-filter evaluation,
//! attribute validation/projection, the `db.*` calls, include resolution, and
//! the CSV preview/validate/stage/dispatch pipeline — lives here.
//!
//! The read-path helpers ([`to_resource_object`], [`pick_permission`],
//! [`project_fields`]) are `pub(crate)` so the `resource_context` middleware can
//! reuse the exact same projection + permission lookup logic. The `?include=`
//! BFS sideloader lives in the inline [`sideload`] module.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use csv_import::{ParsedCsv, PreviewReport, RowErrors, ValidatedRow, preview, validate_rows};
use db::{
    AppendRecord, CreateCsvImport, CreateCsvImportRow, CsvImportRows, CsvImports, Database, Entity,
    FieldRow, Fields, FieldsFilter, PermissionRow, Record, Resources,
};
use ledger::Ledger;
use queue::{Queue, QueueExt};
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::rules::{self, max_length, one_of, required_str};
use validation::{ParamError, ValidationErrors, Validator};

use crate::context::{Action, ResourceContext};
use crate::handlers::auth::principal::Principal;
use crate::http::list_query::ListOptions;
use crate::jobs::ImportBatchJob;
use crate::services::webhook::WebhookService;

const STRING_MAX: usize = 255;
const TEXT_MAX: usize = 65_536;

/// Soft cap on per-row validation errors surfaced in the 422 response, so a
/// garbage CSV doesn't produce a megabyte JSON body.
const ROW_ERROR_LIMIT: usize = 100;

/// One job ↔ this many CSV rows. Plan-spec value; if you change it, update
/// the docs in both the handler and `ImportBatchJob` together.
const ROWS_PER_JOB: usize = 10;

/// Generic service backing `/v1/{resource}` CRUD + `/import`.
#[derive(Clone)]
pub(crate) struct ResourceService {
    pub(crate) db: Arc<dyn Database>,
    pub(crate) ledger: Arc<dyn Ledger>,
    pub(crate) queue: Arc<dyn Queue>,
    /// Used to fan record mutations out to matching webhooks.
    pub(crate) webhooks: WebhookService,
    /// Injected registry/import repositories (built once from `db`), replacing
    /// the per-call `Repo::new(self.db.clone())` constructions in the methods.
    pub(crate) resources: Resources,
    pub(crate) fields: Fields,
    pub(crate) csv_imports: CsvImports,
    pub(crate) csv_import_rows: CsvImportRows,
}

// ---------------------------------------------------------------------------
// Service-level result / error types the handlers map to HTTP responses.
// ---------------------------------------------------------------------------

/// Domain errors surfaced by the data-plane service. The handler in
/// [`crate::handlers::resources`] maps each variant to the same JSON:API
/// response the former `api` crate produced inline.
pub(crate) enum ServiceError {
    /// Query-string / include parse failures → 400 `from_param_errors`.
    BadParams(Vec<ParamError>),
    /// Body / attribute validation failures → the `ValidationErrors`
    /// `IntoResponse` (422-style aggregated field errors).
    Validation(ValidationErrors),
    /// `data.type` disagreed with the path resource → 409 `TYPE_MISMATCH`.
    TypeMismatch { resource: String },
    /// Row missing, soft-deleted, or filtered out by the permission's
    /// row-filter → 404 `NOT_FOUND` (never 403, to avoid leaking existence).
    NotFound,
    /// Strict per-row CSV validation failed → 422 with per-row pointers.
    RowValidation(RowErrors),
    /// CSV contained no data rows → 400 `EMPTY_CSV`.
    EmptyCsv,
    /// Row count exceeded the staging limit → 413 `TOO_MANY_ROWS`.
    TooManyRows,
    /// Any unexpected DB / ledger / queue failure → 500 with `detail`.
    Internal { detail: &'static str },
}

/// A list (`index`) result: the projected `data` array, the deduped
/// `included` resource objects, and the pagination inputs for the meta block.
pub(crate) struct ListResult {
    pub(crate) data: Vec<Value>,
    pub(crate) included: Vec<Value>,
    pub(crate) limit: i64,
    pub(crate) offset: i64,
    pub(crate) total: i64,
}

/// A single-record read (`show`): the projected resource object plus any
/// sideloaded `included` resources.
pub(crate) struct ShowResult {
    pub(crate) data: Value,
    pub(crate) included: Vec<Value>,
}

/// The fully-built JSON:API `data` object for a mutation (`create`/`replace`/
/// `update`). The handler wraps it in a `Document` with the right status.
pub(crate) struct MutationResult {
    pub(crate) data: Value,
}

impl ResourceService {
    pub(crate) fn new(
        db: Arc<dyn Database>,
        ledger: Arc<dyn Ledger>,
        queue: Arc<dyn Queue>,
        webhooks: WebhookService,
    ) -> Self {
        let resources = Resources::new(Arc::clone(&db));
        let fields = Fields::new(Arc::clone(&db));
        let csv_imports = CsvImports::new(Arc::clone(&db));
        let csv_import_rows = CsvImportRows::new(Arc::clone(&db));
        Self {
            db,
            ledger,
            queue,
            webhooks,
            resources,
            fields,
            csv_imports,
            csv_import_rows,
        }
    }

    // -----------------------------------------------------------------------
    // GET /v1/{resource}
    // -----------------------------------------------------------------------

    /// List records in `ctx.resource`'s table as a JSON:API collection,
    /// honoring the parsed list options and projecting attributes to the
    /// role-allowed fields (further narrowed by `?fields=` when present).
    pub(crate) async fn index(
        &self,
        ctx: &ResourceContext,
        opts: &ListOptions,
    ) -> Result<ListResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        let attribute_fields = select_attribute_fields(&ctx.allowed_fields, opts.select.as_deref());

        let db_opts = opts.to_db();
        let rows = self.db.list(resource_name, &db_opts).await.map_err(|err| {
            tracing::error!(error = %err, resource = %resource_name, "list failed");
            ServiceError::Internal {
                detail: "failed to list records",
            }
        })?;
        let total = self
            .db
            .count(resource_name, Some(&db_opts))
            .await
            .map_err(|err| {
                tracing::error!(error = %err, resource = %resource_name, "count failed");
                ServiceError::Internal {
                    detail: "failed to count records",
                }
            })?;

        let sideload = self.resolve_includes(ctx, opts, &rows).await?;
        let data: Vec<Value> = rows
            .into_iter()
            .map(|r| build_object(resource_name, r, &attribute_fields, &sideload.by_parent))
            .collect();

        Ok(ListResult {
            data,
            included: sideload.included,
            limit: opts.limit,
            offset: opts.offset,
            total,
        })
    }

    // -----------------------------------------------------------------------
    // GET /v1/{resource}/{id}
    // -----------------------------------------------------------------------

    /// Fetch a single record as a JSON:API resource object, projected to the
    /// caller-allowed fields, with any requested `?include=` sideloads.
    pub(crate) async fn show(
        &self,
        ctx: &ResourceContext,
        opts: &ListOptions,
        id: Uuid,
    ) -> Result<ShowResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        let row = match self.db.get(resource_name, id).await {
            Ok(Some(row)) => row,
            Ok(None) => return Err(ServiceError::NotFound),
            Err(err) => {
                tracing::error!(error = %err, resource = %resource_name, id = %id, "get failed");
                return Err(ServiceError::Internal {
                    detail: "failed to get record",
                });
            }
        };

        let sideload = self
            .resolve_includes(ctx, opts, std::slice::from_ref(&row))
            .await?;
        let data = build_object(resource_name, row, &ctx.allowed_fields, &sideload.by_parent);
        Ok(ShowResult {
            data,
            included: sideload.included,
        })
    }

    async fn resolve_includes(
        &self,
        ctx: &ResourceContext,
        opts: &ListOptions,
        rows: &[Record],
    ) -> Result<sideload::Sideload, ServiceError> {
        if opts.include.is_empty() {
            return Ok(sideload::Sideload {
                by_parent: HashMap::new(),
                included: Vec::new(),
            });
        }
        // We deliberately call the resolver even when `rows` is empty so that
        // include-permission validation runs and an unreadable include target
        // yields a 400 rather than slipping through as a silent 200 [].
        match sideload::resolve(self, ctx, rows, &opts.include, &ctx.role).await {
            Ok(s) => Ok(s),
            Err(sideload::SideloadError::BadRequest(errors)) => {
                Err(ServiceError::BadParams(errors))
            }
            Err(sideload::SideloadError::Internal(detail)) => {
                tracing::error!(detail = %detail, "include resolve failed");
                Err(ServiceError::Internal {
                    detail: "failed to resolve includes",
                })
            }
        }
    }

    // -----------------------------------------------------------------------
    // POST /v1/{resource}
    // -----------------------------------------------------------------------

    /// Create a single record: validate `data.type`, project + validate the
    /// attributes against the role-allowed fields, insert, and audit. Returns
    /// the freshly-created resource object (handler responds 201).
    pub(crate) async fn create(
        &self,
        ctx: &ResourceContext,
        principal: Option<&Principal>,
        type_name: Option<&str>,
        attributes: &Map<String, Value>,
        envelope_extras: &Map<String, Value>,
    ) -> Result<MutationResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();

        check_type(type_name, resource_name)?;

        let projected = project_and_validate(attributes, envelope_extras, &ctx.allowed_fields)
            .map_err(ServiceError::Validation)?;

        match self
            .db
            .insert(resource_name, &Value::Object(projected))
            .await
        {
            Ok(record) => {
                self.audit(
                    format!("{resource_name}.created"),
                    principal.map(user_subject),
                    Entity {
                        kind: resource_name.to_owned(),
                        id: record.id.to_string(),
                        label: None,
                    },
                    json!({ "after": record.data.clone() }),
                )
                .await;
                self.webhooks
                    .dispatch_event(&format!("{resource_name}.created"), record.data.clone())
                    .await;
                let data = to_resource_object(resource_name, record, &ctx.allowed_fields);
                Ok(MutationResult { data })
            }
            Err(err) => {
                tracing::error!(error = %err, resource = %resource_name, "insert failed");
                Err(ServiceError::Internal {
                    detail: "failed to create record",
                })
            }
        }
    }

    // -----------------------------------------------------------------------
    // PUT /v1/{resource}/{id}
    // -----------------------------------------------------------------------

    /// Full replacement of a record's attributes. Loads the row (applying the
    /// permission row-filter), runs the same validation pipeline as `create`,
    /// and clobbers the row's `data` JSONB. Returns the post-write object.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn replace(
        &self,
        ctx: &ResourceContext,
        principal: Option<&Principal>,
        id: Uuid,
        type_name: Option<&str>,
        attributes: &Map<String, Value>,
        envelope_extras: &Map<String, Value>,
    ) -> Result<MutationResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();

        check_type(type_name, resource_name)?;

        // Load the existing row so the row-ownership filter can be evaluated
        // *before* spending validation cycles on the body.
        let existing = self.load_writable_row(ctx, principal, id).await?;

        let projected = project_and_validate(attributes, envelope_extras, &ctx.allowed_fields)
            .map_err(ServiceError::Validation)?;

        match self
            .db
            .update(resource_name, existing.id, &Value::Object(projected))
            .await
        {
            Ok(Some(record)) => {
                self.audit(
                    format!("{resource_name}.replaced"),
                    principal.map(user_subject),
                    Entity {
                        kind: resource_name.to_owned(),
                        id: record.id.to_string(),
                        label: None,
                    },
                    json!({ "before": existing.data, "after": record.data.clone() }),
                )
                .await;
                self.webhooks
                    .dispatch_event(&format!("{resource_name}.replaced"), record.data.clone())
                    .await;
                let data = to_resource_object(resource_name, record, &ctx.allowed_fields);
                Ok(MutationResult { data })
            }
            Ok(None) => Err(ServiceError::NotFound),
            Err(err) => {
                tracing::error!(error = %err, resource = %resource_name, %id, "replace failed");
                Err(ServiceError::Internal {
                    detail: "failed to replace record",
                })
            }
        }
    }

    // -----------------------------------------------------------------------
    // PATCH /v1/{resource}/{id}
    // -----------------------------------------------------------------------

    /// Partial update. Only the supplied attributes are validated and merged
    /// over the existing row's `data` (top-level keys overwrite, identical to
    /// the old jsonb `||`); absent fields are preserved.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn update(
        &self,
        ctx: &ResourceContext,
        principal: Option<&Principal>,
        id: Uuid,
        type_name: Option<&str>,
        attributes: &Map<String, Value>,
        envelope_extras: &Map<String, Value>,
    ) -> Result<MutationResult, ServiceError> {
        let resource_name = ctx.resource.name.as_str();

        check_type(type_name, resource_name)?;

        let existing = self.load_writable_row(ctx, principal, id).await?;

        let projected = project_partial(attributes, envelope_extras, &ctx.allowed_fields)
            .map_err(ServiceError::Validation)?;

        // PATCH = shallow-merge the partial over the existing row's data
        // (top-level keys overwrite), then replace wholesale. `existing` is
        // already loaded above, so this adds no extra round-trip.
        let mut merged = if let Value::Object(map) = existing.data.clone() {
            map
        } else {
            Map::new()
        };
        merged.extend(projected);
        match self
            .db
            .update(resource_name, existing.id, &Value::Object(merged))
            .await
        {
            Ok(Some(record)) => {
                self.audit(
                    format!("{resource_name}.updated"),
                    principal.map(user_subject),
                    Entity {
                        kind: resource_name.to_owned(),
                        id: record.id.to_string(),
                        label: None,
                    },
                    json!({ "before": existing.data, "after": record.data.clone() }),
                )
                .await;
                self.webhooks
                    .dispatch_event(&format!("{resource_name}.updated"), record.data.clone())
                    .await;
                let data = to_resource_object(resource_name, record, &ctx.allowed_fields);
                Ok(MutationResult { data })
            }
            Ok(None) => Err(ServiceError::NotFound),
            Err(err) => {
                tracing::error!(error = %err, resource = %resource_name, %id, "patch failed");
                Err(ServiceError::Internal {
                    detail: "failed to update record",
                })
            }
        }
    }

    // -----------------------------------------------------------------------
    // DELETE /v1/{resource}/{id}
    // -----------------------------------------------------------------------

    /// Soft-delete a record (sets `deleted_at`). Rows the caller can't see
    /// (missing, already deleted, or filtered out) yield `NotFound` — never a
    /// 403 — to avoid leaking row existence. On success the handler responds
    /// 204 with an empty body.
    pub(crate) async fn destroy(
        &self,
        ctx: &ResourceContext,
        principal: Option<&Principal>,
        id: Uuid,
    ) -> Result<(), ServiceError> {
        let resource_name = ctx.resource.name.as_str();

        let existing = self.load_writable_row(ctx, principal, id).await?;

        match self.db.delete(resource_name, existing.id).await {
            Ok(true) => {
                self.audit(
                    format!("{resource_name}.deleted"),
                    principal.map(user_subject),
                    Entity {
                        kind: resource_name.to_owned(),
                        id: existing.id.to_string(),
                        label: None,
                    },
                    json!({ "before": existing.data }),
                )
                .await;
                self.webhooks
                    .dispatch_event(
                        &format!("{resource_name}.deleted"),
                        json!({ "id": existing.id }),
                    )
                    .await;
                Ok(())
            }
            // A `false` here means another request slipped in between the load
            // and the delete; treat it the same as a fresh 404 so the caller
            // doesn't have to differentiate.
            Ok(false) => Err(ServiceError::NotFound),
            Err(err) => {
                tracing::error!(error = %err, resource = %resource_name, %id, "delete failed");
                Err(ServiceError::Internal {
                    detail: "failed to delete record",
                })
            }
        }
    }

    /// Load the row by id, then evaluate the permission's row-level `filters`
    /// against it. Returns the row on success, or `NotFound` on missing /
    /// not-owned — both rejection cases use 404 so a caller can't probe which
    /// ids exist outside their scope.
    async fn load_writable_row(
        &self,
        ctx: &ResourceContext,
        principal: Option<&Principal>,
        id: Uuid,
    ) -> Result<Record, ServiceError> {
        let resource_name = ctx.resource.name.as_str();
        let row = match self.db.get(resource_name, id).await {
            Ok(Some(row)) => row,
            Ok(None) => return Err(ServiceError::NotFound),
            Err(err) => {
                tracing::error!(error = %err, resource = %resource_name, %id, "load failed");
                return Err(ServiceError::Internal {
                    detail: "failed to load record",
                });
            }
        };
        if !row_matches_filters(&row, ctx.filters.as_ref(), principal) {
            // Deliberately a 404 (not 403): exposing "exists but you can't
            // touch it" is an information leak. Audit logs still capture the
            // role and principal upstream of this point.
            tracing::debug!(
                resource = %resource_name,
                %id,
                role = %ctx.role,
                "row-filter rejected write",
            );
            return Err(ServiceError::NotFound);
        }
        Ok(row)
    }

    /// Append a best-effort audit record for a record mutation. A ledger
    /// failure is logged and swallowed — it must never turn a successful write
    /// into an error.
    async fn audit(&self, action: String, subject: Option<Entity>, object: Entity, data: Value) {
        crate::services::audit::append(
            &self.ledger,
            AppendRecord {
                action,
                subject,
                object: Some(object),
                data: Some(data),
                ..Default::default()
            },
        )
        .await;
    }

    // -----------------------------------------------------------------------
    // POST /v1/{resource}/import?action=<preview|import>
    // -----------------------------------------------------------------------

    /// Synchronously analyze the uploaded CSV against the role-visible schema
    /// and return a structured preview report.
    #[allow(clippy::unused_self)]
    pub(crate) fn import_preview(
        &self,
        ctx: &ResourceContext,
        parsed: &ParsedCsv,
    ) -> PreviewReport {
        preview(parsed, &ctx.allowed_fields)
    }

    /// Strictly validate every CSV row, stage the rows in
    /// `csv_imports`/`csv_import_rows`, dispatch a job batch of ≤10-row
    /// inserts, and stamp the batch id. Returns the dispatch summary; the
    /// handler renders it as `202 Accepted`.
    pub(crate) async fn import_dispatch(
        &self,
        ctx: &ResourceContext,
        parsed: &ParsedCsv,
        created_by: Option<Uuid>,
        resource_name: &str,
    ) -> Result<ImportDispatch, ServiceError> {
        // `Fields::list` is reserved for future cross-checks (e.g. flagging a
        // CSV that targets a field the caller can't write); validation only
        // uses the role-writable subset already on `ctx.allowed_fields`. The
        // load costs ~one query and keeps us honest about field state.
        if let Err(err) = self
            .fields
            .list(FieldsFilter {
                resource_id: Some(ctx.resource.id),
            })
            .await
        {
            tracing::error!(error = %err, resource = %resource_name, "fields load failed");
            return Err(ServiceError::Internal {
                detail: "import failed",
            });
        }

        let validated = match validate_rows(parsed, &ctx.allowed_fields) {
            Ok(v) => v,
            Err(errs) => return Err(ServiceError::RowValidation(errs)),
        };

        if validated.is_empty() {
            return Err(ServiceError::EmptyCsv);
        }

        let Ok(total_rows) = i32::try_from(validated.len()) else {
            return Err(ServiceError::TooManyRows);
        };

        let (import_id, row_ids) =
            stage_rows(self, ctx.resource.id, created_by, total_rows, validated).await?;

        let jobs: Vec<ImportBatchJob> = row_ids
            .chunks(ROWS_PER_JOB)
            .map(|chunk| ImportBatchJob {
                import_id,
                row_ids: chunk.to_vec(),
            })
            .collect();
        let batch_count = jobs.len();

        let batch_name = format!("import:{resource_name}");
        let batch_options = json!({
            "import_id": import_id,
            "resource": resource_name,
        });

        let dispatched = match self
            .queue
            .dispatch_batch(&batch_name, jobs, batch_options)
            .await
        {
            Ok(d) => d,
            Err(err) => {
                tracing::error!(error = %err, "dispatch_batch failed");
                return Err(ServiceError::Internal {
                    detail: "import failed",
                });
            }
        };

        stamp_batch_id(self, import_id, dispatched.batch_id).await?;

        Ok(ImportDispatch {
            import_id,
            batch_id: dispatched.batch_id,
            total_rows,
            batch_count,
            rows_per_job: ROWS_PER_JOB,
        })
    }
}

/// Summary of a dispatched CSV import, rendered by the handler as the
/// `202 Accepted` JSON:API body.
pub(crate) struct ImportDispatch {
    pub(crate) import_id: Uuid,
    pub(crate) batch_id: Uuid,
    pub(crate) total_rows: i32,
    pub(crate) batch_count: usize,
    pub(crate) rows_per_job: usize,
}

// ---------------------------------------------------------------------------
// Read-path helpers (shared with the `resource_context` middleware and the
// inline `sideload` resolver below).
// ---------------------------------------------------------------------------

/// Build a JSON:API resource object `{ type, id, attributes }` from a record
/// row, projecting `record.data` to the rows in `attribute_fields`.
/// `created_at` / `updated_at` are always synthesized.
pub(crate) fn to_resource_object(
    resource: &str,
    record: Record,
    attribute_fields: &[FieldRow],
) -> Value {
    let source = if let Value::Object(map) = record.data {
        map
    } else {
        Map::new()
    };
    let mut attributes = Map::new();
    for field in attribute_fields {
        if let Some(v) = source.get(&field.name) {
            attributes.insert(field.name.clone(), v.clone());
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

/// Find the `(role, action)` permission row for the caller, or `None` if the
/// role has no permission for that action on the resource.
pub(crate) fn pick_permission<'a>(
    permissions: &'a [PermissionRow],
    role: &str,
    action: Action,
) -> Option<&'a PermissionRow> {
    permissions
        .iter()
        .find(|p| p.role == role && p.action == action.as_str())
}

/// Intersect the resource's field rows with the names listed in the
/// permission's `fields` jsonb array. A permission `fields` value that isn't a
/// JSON array (or is empty) yields an empty allowed set — "no fields visible" —
/// never "all fields visible."
pub(crate) fn project_fields(fields: &[FieldRow], permission_fields: &Value) -> Vec<FieldRow> {
    let Some(allowed) = permission_fields.as_array() else {
        return Vec::new();
    };
    let allowed_names: HashSet<&str> = allowed.iter().filter_map(|v| v.as_str()).collect();
    fields
        .iter()
        .filter(|f| allowed_names.contains(f.name.as_str()))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Response-shaping helpers (data only — the handler wraps these in Documents).
// ---------------------------------------------------------------------------

fn build_object(
    resource_name: &str,
    record: Record,
    attribute_fields: &[FieldRow],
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

/// Narrow `allowed_fields` to those explicitly requested via `?fields=...`,
/// preserving the order from the registry (not the request). When no `fields`
/// param was given, the full allowed set is returned.
fn select_attribute_fields(allowed: &[FieldRow], requested: Option<&[String]>) -> Vec<FieldRow> {
    let Some(requested) = requested else {
        return allowed.to_vec();
    };
    let want: HashSet<&str> = requested.iter().map(String::as_str).collect();
    allowed
        .iter()
        .filter(|f| want.contains(f.name.as_str()))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Audit subject + type-check helpers.
// ---------------------------------------------------------------------------

/// The acting-user subject for an audit entry. Callers `.map` this over the
/// optional principal — a `None` principal (a resource that opts into
/// `allow_anonymous_access`) records no subject.
fn user_subject(principal: &Principal) -> Entity {
    let user = principal.user();
    Entity {
        kind: "user".to_owned(),
        id: user.id.to_string(),
        label: Some(user.name.clone()),
    }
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

// ---------------------------------------------------------------------------
// Row-level permission filter evaluation.
// ---------------------------------------------------------------------------

/// Evaluate the JSONB `filters` array from a permission row against a fetched
/// record. `None` filters (no row-level constraint configured) is always a
/// match. Each filter is `{field, operator, claim}`; today we only support
/// `operator: eq` and `claim: id`, which covers the "row-belongs-to-caller"
/// pattern. Unknown operators or claims fail closed.
fn row_matches_filters(
    record: &Record,
    filters: Option<&Value>,
    principal: Option<&Principal>,
) -> bool {
    let Some(filter_array) = filters.and_then(Value::as_array) else {
        return true;
    };
    if filter_array.is_empty() {
        return true;
    }
    for filter in filter_array {
        let Some(obj) = filter.as_object() else {
            tracing::warn!(?filter, "permission filter is not an object — rejecting");
            return false;
        };
        let field = obj.get("field").and_then(Value::as_str).unwrap_or("");
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        let claim = obj.get("claim").and_then(Value::as_str);
        let expected = claim.and_then(|c| resolve_claim(c, principal));
        let actual = record.data.get(field);
        if !filter_op_matches(operator, actual, expected.as_ref()) {
            return false;
        }
    }
    true
}

/// Resolve a `claim:` reference to a concrete `serde_json::Value` from the
/// authenticated principal. Today only `id` is supported (the user's UUID
/// rendered as a string, matching how relation fields are stored).
fn resolve_claim(claim: &str, principal: Option<&Principal>) -> Option<Value> {
    let principal = principal?;
    if claim == "id" {
        return Some(Value::String(principal.user().id.to_string()));
    }
    tracing::warn!(claim = claim, "unknown permission claim — failing closed");
    None
}

fn filter_op_matches(op: &str, actual: Option<&Value>, expected: Option<&Value>) -> bool {
    match op {
        "eq" => match (actual, expected) {
            (Some(a), Some(e)) => a == e,
            _ => false,
        },
        other => {
            tracing::warn!(
                op = other,
                "unsupported row-filter operator — failing closed"
            );
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Attribute validation / projection.
// ---------------------------------------------------------------------------

/// Validate the JSON:API envelope and the resource attributes together,
/// aggregating every failure into one `ValidationErrors`.
///
/// - `envelope_extras`: non-standard members of `data`, each flagged as
///   `unknown_field` with pointer `/data/<key>`.
/// - `attributes` ∩ `allowed_fields`: attributes outside the role+action's
///   allowed set are flagged as `unknown_field` at `/data/attributes/<key>`.
/// - For each allowed field, run required + type-shape + declared rules,
///   returning a projected map ready to persist as the JSONB `data` column.
fn project_and_validate(
    attributes: &Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[FieldRow],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed_names: HashSet<&str> = allowed_fields.iter().map(|f| f.name.as_str()).collect();

    // Envelope-level unknowns get absolute pointers (`/data/<key>`) so the
    // client knows the problem is the JSON:API envelope, not the attributes.
    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for key in attributes.keys() {
        if !allowed_names.contains(key.as_str()) {
            v.push(
                key.clone(),
                "unknown_field",
                format!("field `{key}` is not allowed"),
            );
        }
    }

    for field in allowed_fields {
        match attributes.get(&field.name) {
            None | Some(Value::Null) => {
                if field.required && !has_default(field) {
                    v.push(&field.name, "required", "must not be empty");
                }
            }
            Some(value) => {
                validate_field_value(&mut v, field, value);
                out.insert(field.name.clone(), value.clone());
            }
        }
    }

    v.finish().map(|()| out)
}

/// PATCH-flavored variant of [`project_and_validate`]: only the attributes the
/// client actually sent are projected and type-checked. A required field that
/// isn't present in the request body is preserved. Envelope-level unknowns and
/// unknown attribute names are still flagged with the same pointers.
fn project_partial(
    attributes: &Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[FieldRow],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed: HashMap<&str, &FieldRow> = allowed_fields
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();

    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for (key, value) in attributes {
        let Some(field) = allowed.get(key.as_str()) else {
            v.push(
                key.clone(),
                "unknown_field",
                format!("field `{key}` is not allowed"),
            );
            continue;
        };
        // PATCH semantics for a literal-null on a required field: callers can't
        // blank out a required column via partial update. Allow null through
        // only for optional fields so JSONB merge stores it.
        if matches!(value, Value::Null) {
            if field.required {
                v.push(&field.name, "required", "must not be empty");
                continue;
            }
            out.insert(field.name.clone(), Value::Null);
            continue;
        }
        validate_field_value(&mut v, field, value);
        out.insert(field.name.clone(), value.clone());
    }

    v.finish().map(|()| out)
}

/// Build the absolute JSON pointer `/data/<key>` with RFC 6901 escaping for
/// `~` and `/` inside the key. Used when reporting envelope-level errors.
fn data_pointer_for(key: &str) -> String {
    let mut out = String::with_capacity("/data/".len() + key.len());
    out.push_str("/data/");
    for c in key.chars() {
        match c {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            other => out.push(other),
        }
    }
    out
}

/// A field has a usable default when `default_value` is `Some(non-null)`.
const fn has_default(field: &FieldRow) -> bool {
    !matches!(field.default_value, None | Some(Value::Null))
}

fn validate_field_value(v: &mut Validator, field: &FieldRow, value: &Value) {
    let name = field.name.as_str();
    match field.field_type.as_str() {
        "string" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if field.required {
                if let Err((code, msg)) = required_str(s) {
                    v.push(name, code, msg);
                }
            }
            if let Err((code, msg)) = max_length(s, STRING_MAX) {
                v.push(name, code, msg);
            }
        }
        "text" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if let Err((code, msg)) = max_length(s, TEXT_MAX) {
                v.push(name, code, msg);
            }
        }
        "number" if !value.is_number() => {
            v.push(name, "invalid_type", "must be a number");
            return;
        }
        "boolean" if !value.is_boolean() => {
            v.push(name, "invalid_type", "must be a boolean");
            return;
        }
        "datetime" | "timestamp" if !value.is_string() => {
            v.push(name, "invalid_type", "must be an ISO 8601 datetime string");
            return;
        }
        "uuid" | "relation" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a UUID string");
                return;
            };
            if Uuid::parse_str(s).is_err() {
                v.push(name, "invalid_uuid", "must be a valid UUID");
            }
        }
        "enum" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            let allowed: Vec<&str> = field
                .enum_values
                .as_ref()
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if let Err((code, msg)) = one_of(s, &allowed) {
                v.push(name, code, msg);
            }
        }
        // `json` accepts any shape; unknown types pass through untouched.
        _ => {}
    }
    apply_declared_validations(v, field, value);
}

/// Run the per-field declarative `validations` rules (`minLength`, `integer`,
/// `min`, `max`, …) loaded from the field's `validations` JSONB. Skips when the
/// value's JSON shape doesn't match the rule.
fn apply_declared_validations(v: &mut Validator, field: &FieldRow, value: &Value) {
    let name = field.name.as_str();
    let Some(arr) = field.validations.as_ref().and_then(Value::as_array) else {
        return;
    };
    for rule in arr {
        let Some(obj) = rule.as_object() else {
            v.push(name, "invalid_rule", "validation rule must be an object");
            continue;
        };
        let Some(rule_name) = obj.get("rule").and_then(Value::as_str) else {
            v.push(name, "invalid_rule", "validation rule is missing `rule`");
            continue;
        };
        match rule_name {
            "minLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(min) = rule_usize(obj) else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`minLength` needs a non-negative integer `value`",
                    );
                    continue;
                };
                if let Err((code, msg)) = rules::min_length(s, min) {
                    v.push(name, code, msg);
                }
            }
            "maxLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(max) = rule_usize(obj) else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`maxLength` needs a non-negative integer `value`",
                    );
                    continue;
                };
                if let Err((code, msg)) = max_length(s, max) {
                    v.push(name, code, msg);
                }
            }
            "integer" => {
                let Some(n) = value.as_f64() else { continue };
                if let Err((code, msg)) = rules::integer(n) {
                    v.push(name, code, msg);
                }
            }
            "min" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`min` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::min(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "max" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`max` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::max(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "pattern" => {
                v.push(
                    name,
                    "invalid_rule",
                    "`pattern` validation is not yet implemented",
                );
            }
            other => {
                v.push(
                    name,
                    "invalid_rule",
                    format!("unknown validation rule `{other}`"),
                );
            }
        }
    }
}

fn rule_usize(obj: &Map<String, Value>) -> Option<usize> {
    let n = obj.get("value")?.as_u64()?;
    usize::try_from(n).ok()
}

// ---------------------------------------------------------------------------
// CSV import staging.
// ---------------------------------------------------------------------------

/// Persist the validated rows as one `csv_imports` row + N `csv_import_rows`
/// rows in a single transaction. Returns `(import_id, row_ids)` in row-index
/// order so callers can chunk the ids into per-job slices.
async fn stage_rows(
    service: &ResourceService,
    resource_id: Uuid,
    created_by: Option<Uuid>,
    total_rows: i32,
    validated: Vec<ValidatedRow>,
) -> Result<(Uuid, Vec<Uuid>), ServiceError> {
    let mut tx = service.db.begin().await.map_err(|err| {
        tracing::error!(error = %err, "begin transaction failed");
        ServiceError::Internal {
            detail: "import failed",
        }
    })?;

    let import_id = service
        .csv_imports
        .create_in(
            &mut *tx,
            &CreateCsvImport {
                resource_id,
                created_by,
                total_rows,
            },
        )
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_imports insert failed");
            ServiceError::Internal {
                detail: "import failed",
            }
        })?;

    let row_inputs: Vec<CreateCsvImportRow> = validated
        .into_iter()
        .map(|r| CreateCsvImportRow {
            row_index: i32::try_from(r.row_index).unwrap_or(i32::MAX),
            payload: Value::Object(r.attributes),
        })
        .collect();

    let row_ids = service
        .csv_import_rows
        .create_many_in(&mut *tx, import_id, &row_inputs)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_import_rows bulk insert failed");
            ServiceError::Internal {
                detail: "import failed",
            }
        })?;

    tx.commit().await.map_err(|err| {
        tracing::error!(error = %err, "stage commit failed");
        ServiceError::Internal {
            detail: "import failed",
        }
    })?;

    Ok((import_id, row_ids))
}

/// Stamp `csv_imports.batch_id` after the queue accepts the batch. Separate
/// transaction so the dispatcher can fail without leaving a half-staged import
/// row.
async fn stamp_batch_id(
    service: &ResourceService,
    import_id: Uuid,
    batch_id: Uuid,
) -> Result<(), ServiceError> {
    let mut tx = service.db.begin().await.map_err(|err| {
        tracing::error!(error = %err, "batch-id-stamp begin failed");
        ServiceError::Internal {
            detail: "import failed",
        }
    })?;
    service
        .csv_imports
        .set_batch_id_in(&mut *tx, import_id, batch_id)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_imports.batch_id update failed");
            ServiceError::Internal {
                detail: "import failed",
            }
        })?;
    tx.commit().await.map_err(|err| {
        tracing::error!(error = %err, "batch-id-stamp commit failed");
        ServiceError::Internal {
            detail: "import failed",
        }
    })?;
    Ok(())
}

/// Soft cap on per-row CSV validation errors surfaced in the 422 response.
/// Exposed so the handler can render the same truncation behavior the `api`
/// crate did inline.
pub(crate) const fn row_error_limit() -> usize {
    ROW_ERROR_LIMIT
}

// ---------------------------------------------------------------------------
// `?include=` BFS sideloader (kept private to the service).
// ---------------------------------------------------------------------------

mod sideload {
    //! BFS include resolver for JSON:API `?include=`.
    //!
    //! Walks the parsed [`IncludeTree`] one level at a time, batching DB
    //! fetches by target type so the cost is bounded by (depth × distinct
    //! target types) rather than (parent records × tree size).
    //!
    //! Permission policy: every included resource type runs through the same
    //! `(role, read) → pick_permission → project_fields` machinery the parent
    //! endpoint uses. A role that can't read a target type returns a 400
    //! `INVALID_INCLUDE` from this resolver.
    //!
    //! Row-level visibility (`permission.filters`) is applied to included
    //! records in-memory after the bulk fetch. A row that fails the filter
    //! becomes a `{ "data": null }` linkage on the parent and is absent from
    //! `included`. Filter coercion is intentionally narrow in v1: only the
    //! `value` form of `eq` / `neq` is honored; `claim`-based filters are
    //! skipped with a warn-log.
    //!
    //! Cycle handling: a `HashSet<(type, id)>` shared across the whole tree
    //! prevents both re-emission and re-traversal.

    use std::collections::{HashMap, HashSet};

    use db::{Cardinality, FieldRow, Record, ResourceWithRelations};
    use serde_json::{Map, Value, json};
    use uuid::Uuid;
    use validation::ParamError;

    use super::{ResourceService, pick_permission, project_fields, to_resource_object};
    use crate::context::{Action, ResourceContext};
    use crate::http::include_query::IncludeTree;

    /// Output of [`resolve`]. `by_parent` is keyed by the parent record id and
    /// carries one entry per requested top-level relation (linkages, never
    /// nested). `included` is a deduped, flat list of resource objects ready
    /// to be passed to `validation::Document::with_included`.
    pub(super) struct Sideload {
        pub(super) by_parent: HashMap<Uuid, Map<String, Value>>,
        pub(super) included: Vec<Value>,
    }

    pub(super) enum SideloadError {
        /// Surface to the caller as a 400 JSON:API error envelope.
        BadRequest(Vec<ParamError>),
        /// Unexpected DB / lookup failure; the handler logs and emits a 500.
        Internal(String),
    }

    /// Walk the include tree.
    ///
    /// `parent_records` is the set of rows the GET handler is about to
    /// serialize. `parent_ctx.allowed_fields` is the role-projected field set
    /// used both to read FK values from records and (with `parent_ctx.role`)
    /// to look up further permissions on transitively-included types.
    pub(super) async fn resolve(
        service: &ResourceService,
        parent_ctx: &ResourceContext,
        parent_records: &[Record],
        include: &IncludeTree,
        role: &str,
    ) -> Result<Sideload, SideloadError> {
        let mut sideload = Sideload {
            by_parent: HashMap::new(),
            included: Vec::new(),
        };
        if include.is_empty() {
            return Ok(sideload);
        }
        // Note: we do NOT short-circuit on an empty parent_records — the
        // include tree must still be validated against the caller's
        // permissions, so a role that can't read an included target gets a
        // 400 even when the parent query happened to return zero rows.

        let mut cache: HashMap<String, ResourceWithRelations> = HashMap::new();
        let mut seen: HashSet<(String, Uuid)> = HashSet::new();
        let mut errors: Vec<ParamError> = Vec::new();

        // Seed the BFS with one frame describing the parent.
        let mut current: Vec<Frame> = vec![Frame {
            type_name: parent_ctx.resource.name.clone(),
            records: parent_records.to_vec(),
            allowed_fields: parent_ctx.allowed_fields.clone(),
            subtree: include.clone(),
            is_root: true,
        }];

        while !current.is_empty() {
            let mut next: Vec<Frame> = Vec::new();

            for frame in &current {
                for (relation_name, subtree) in frame.subtree.iter() {
                    let outcome = process_relation(
                        service,
                        role,
                        frame,
                        relation_name,
                        subtree,
                        &mut cache,
                        &mut seen,
                        &mut sideload,
                    )
                    .await;
                    match outcome {
                        Ok(Some(next_frame)) => next.push(next_frame),
                        Ok(None) => {}
                        Err(StepError::Bad(e)) => errors.push(e),
                        Err(StepError::Fatal(msg)) => return Err(SideloadError::Internal(msg)),
                    }
                }
            }

            current = next;
        }

        if !errors.is_empty() {
            return Err(SideloadError::BadRequest(errors));
        }
        Ok(sideload)
    }

    struct Frame {
        type_name: String,
        records: Vec<Record>,
        allowed_fields: Vec<FieldRow>,
        subtree: IncludeTree,
        /// `true` only for the parent frame. Relationships on the parent are
        /// merged into the response `data` objects by the GET handler; for
        /// child frames we don't emit relationships blocks on the included
        /// resources themselves (v1 keeps included as flat as possible).
        is_root: bool,
    }

    enum StepError {
        Bad(ParamError),
        Fatal(String),
    }

    #[allow(clippy::too_many_arguments)]
    async fn process_relation(
        service: &ResourceService,
        role: &str,
        frame: &Frame,
        relation_name: &str,
        subtree: &IncludeTree,
        cache: &mut HashMap<String, ResourceWithRelations>,
        seen: &mut HashSet<(String, Uuid)>,
        sideload: &mut Sideload,
    ) -> Result<Option<Frame>, StepError> {
        let field = frame
            .allowed_fields
            .iter()
            .find(|f| f.name == relation_name)
            .ok_or_else(|| {
                StepError::Bad(bad(format!(
                    "include {relation_name:?} is not a readable relation of {:?}",
                    frame.type_name
                )))
            })?;

        if field.field_type != "relation" {
            return Err(StepError::Bad(bad(format!(
                "field {relation_name:?} of {:?} is not a relation",
                frame.type_name
            ))));
        }

        let rel = field.relation().ok_or_else(|| {
            StepError::Bad(bad(format!(
                "field {relation_name:?} of {:?} is missing relation metadata",
                frame.type_name
            )))
        })?;

        if rel.cardinality != Cardinality::ManyToOne {
            return Err(StepError::Bad(bad(format!(
                "relation {relation_name:?} of {:?} has unsupported cardinality \
                 (v1 only supports many-to-one)",
                frame.type_name
            ))));
        }

        let target_type = rel.resource.as_str();

        if !cache.contains_key(target_type) {
            let loaded = service
                .resources
                .find(target_type)
                .await
                .map_err(|e| StepError::Fatal(format!("load target {target_type:?}: {e}")))?
                .ok_or_else(|| {
                    StepError::Bad(bad(format!(
                        "include target resource {target_type:?} does not exist"
                    )))
                })?;
            cache.insert(target_type.to_owned(), loaded);
        }
        let target = &cache[target_type];

        let perm = pick_permission(&target.permissions, role, Action::Read).ok_or_else(|| {
            StepError::Bad(bad(format!(
                "role {role:?} may not read {target_type:?} \
                 — cannot include {relation_name:?}"
            )))
        })?;
        let allowed = project_fields(&target.fields, &perm.fields);
        let perm_filters: Vec<JsonFilter> = perm
            .filters
            .as_ref()
            .map(coerce_permission_filters)
            .unwrap_or_default();

        // Collect FK values per parent record.
        let mut back_pointers: Vec<(Uuid, Option<Uuid>)> = Vec::with_capacity(frame.records.len());
        let mut id_set: HashSet<Uuid> = HashSet::new();
        for record in &frame.records {
            let raw = record.data.as_object().and_then(|m| m.get(relation_name));
            let fk = extract_fk(raw, record.id, relation_name);
            back_pointers.push((record.id, fk));
            if let Some(id) = fk {
                id_set.insert(id);
            }
        }

        // Bulk-load by id, then apply permission row-filters in-memory.
        let ids: Vec<Uuid> = id_set.iter().copied().collect();
        let loaded = service
            .db
            .list_by_ids(target_type, &ids)
            .await
            .map_err(|e| StepError::Fatal(format!("list_by_ids {target_type:?}: {e}")))?;
        let rows_by_id: HashMap<Uuid, Record> = loaded
            .into_iter()
            .filter(|r| perm_filters.iter().all(|f| filter_matches(f, &r.data)))
            .map(|r| (r.id, r))
            .collect();

        // Set linkages on parent records (root frame only — children don't
        // re-emit relationships on themselves in v1).
        if frame.is_root {
            for (parent_id, fk) in &back_pointers {
                let linkage = match fk {
                    Some(id) if rows_by_id.contains_key(id) => json!({
                        "data": { "type": target_type, "id": id.to_string() }
                    }),
                    _ => json!({ "data": null }),
                };
                sideload
                    .by_parent
                    .entry(*parent_id)
                    .or_default()
                    .insert(relation_name.to_owned(), linkage);
            }
        }

        // Emit included entries (deduped) + queue next-level frame if there's
        // a subtree under this relation.
        let mut next_records = Vec::new();
        for (id, row) in rows_by_id {
            if seen.insert((target_type.to_owned(), id)) {
                sideload
                    .included
                    .push(to_resource_object(target_type, row.clone(), &allowed));
                next_records.push(row);
            }
            // Already-seen records aren't followed again — that's the cycle
            // termination.
        }

        if subtree.is_empty() || next_records.is_empty() {
            return Ok(None);
        }
        Ok(Some(Frame {
            type_name: target_type.to_owned(),
            records: next_records,
            allowed_fields: allowed,
            subtree: subtree.clone(),
            is_root: false,
        }))
    }

    fn extract_fk(raw: Option<&Value>, parent_id: Uuid, field: &str) -> Option<Uuid> {
        let value = raw?;
        if value.is_null() {
            return None;
        }
        if let Some(s) = value.as_str() {
            return Uuid::parse_str(s).ok().or_else(|| {
                tracing::warn!(
                    relation = %field,
                    parent_id = %parent_id,
                    raw = %s,
                    "FK value is not a valid UUID; treating as null",
                );
                None
            });
        }
        tracing::warn!(
            relation = %field,
            parent_id = %parent_id,
            shape = ?value,
            "FK value has unsupported shape; treating as null",
        );
        None
    }

    /// One element of `permission.filters` coerced into a Rust check.
    #[derive(Debug)]
    struct JsonFilter {
        field: String,
        op: FilterOp,
        value: Value,
    }

    #[derive(Debug)]
    enum FilterOp {
        Eq,
        Neq,
    }

    fn coerce_permission_filters(value: &Value) -> Vec<JsonFilter> {
        let Some(arr) = value.as_array() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in arr {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(field) = obj.get("field").and_then(Value::as_str) else {
                continue;
            };
            let Some(operator) = obj.get("operator").and_then(Value::as_str) else {
                continue;
            };
            let op = match operator {
                "eq" => FilterOp::Eq,
                "neq" => FilterOp::Neq,
                other => {
                    tracing::warn!(
                        operator = %other,
                        field = %field,
                        "permission filter operator not supported in includes (v1); skipping clause",
                    );
                    continue;
                }
            };
            let Some(value) = obj.get("value").cloned() else {
                // `claim`-based filters need the caller's claims; v1 doesn't
                // wire those in. Skip the clause to match the read handler's
                // current (no-filter) behavior.
                if obj.contains_key("claim") {
                    tracing::warn!(
                        field = %field,
                        "claim-based permission filters not yet supported in includes (v1); skipping clause",
                    );
                }
                continue;
            };
            out.push(JsonFilter {
                field: field.to_owned(),
                op,
                value,
            });
        }
        out
    }

    fn filter_matches(filter: &JsonFilter, data: &Value) -> bool {
        let actual = data.as_object().and_then(|m| m.get(&filter.field));
        match filter.op {
            FilterOp::Eq => actual == Some(&filter.value),
            FilterOp::Neq => actual != Some(&filter.value),
        }
    }

    fn bad(detail: String) -> ParamError {
        ParamError {
            parameter: "include".to_owned(),
            code: "INVALID_INCLUDE",
            detail,
        }
    }
}
