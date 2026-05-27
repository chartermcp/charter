//! BFS include resolver for JSON:API `?include=`.
//!
//! Walks the parsed [`IncludeTree`] one level at a time, batching DB
//! fetches by target type so the cost is bounded by (depth × distinct
//! target types) rather than (parent records × tree size).
//!
//! Permission policy: every included resource type runs through the same
//! `(role, read) → pick_permission → project_fields` machinery the parent
//! endpoint uses. A role that can't read a target type returns a 400
//! `INVALID_INCLUDE` from this resolver — the request itself was legal,
//! the include subtree wasn't, and 400 conveys "remove this include"
//! more clearly than a 403 would.
//!
//! Row-level visibility (`permission.filters`) is applied to included
//! records in-memory after the bulk fetch. A row that fails the filter
//! becomes a `{ "data": null }` linkage on the parent and is absent from
//! `included`. Filter coercion is intentionally narrow in v1: only the
//! `value` form of `eq` / `neq` is honored; `claim`-based filters are
//! skipped with a warn-log to preserve the existing read-handler behavior
//! (which doesn't apply any of these filters today).
//!
//! Cycle handling: a `HashSet<(type, id)>` shared across the whole tree
//! prevents both re-emission and re-traversal. Combined with the depth
//! cap on the parser, the loop terminates.

use std::collections::{HashMap, HashSet};

use db::{Cardinality, FieldRow, Record, ResourceWithRelations, Resources};
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::ParamError;

use crate::AppState;
use crate::context::{Action, ResourceContext};
use crate::handlers::include_query::IncludeTree;
use crate::handlers::read_helpers::{pick_permission, project_fields, to_resource_object};

/// Output of [`resolve`]. `by_parent` is keyed by the parent record id and
/// carries one entry per requested top-level relation (linkages, never
/// nested). `included` is a deduped, flat list of resource objects ready
/// to be passed to `validation::Document::with_included`.
pub(crate) struct Sideload {
    pub(crate) by_parent: HashMap<Uuid, Map<String, Value>>,
    pub(crate) included: Vec<Value>,
}

pub(crate) enum SideloadError {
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
pub(crate) async fn resolve(
    state: &AppState,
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
                    state,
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
    state: &AppState,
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
        let loaded = Resources::new(state.auth.pool.clone())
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
    let loaded = state
        .client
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
