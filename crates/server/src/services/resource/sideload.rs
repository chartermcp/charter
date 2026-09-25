//! BFS include resolver for JSON:API `?include=`. Walks the parsed
//! [`IncludeTree`] one level at a time, batching DB fetches by target type.
//! Applies the same read-permission + row-filter checks as the parent
//! endpoint, including `claim`-based filters resolved against the caller's
//! [`Principal`]. A shared `HashSet<(type, id)>` prevents re-emission and
//! cycles.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use kernel::db::{Cardinality, Record, ResourceField, ResourceWithRelations};
use kernel::validation::{ParamError, codes};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{ResourceService, filters, pick_permission, project_fields, to_resource_object};
use crate::context::{Action, ResourceContext};
use crate::handlers::auth::principal::Principal;
use crate::http::include_query::IncludeTree;

/// Output of [`resolve`]: `by_parent` carries one linkage entry per parent
/// record per top-level relation; `included` is a deduped flat resource list.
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

/// Walk the include tree for `parent_records`, projecting FK/relation
/// lookups through `parent_ctx.allowed_fields` and `role`.
pub(super) async fn resolve(
    service: &ResourceService,
    parent_ctx: &ResourceContext,
    principal: Option<&Principal>,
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
    // The include tree must still be permission-validated even with zero
    // parent rows, so this doesn't return early on an empty `parent_records`.

    let mut cache: HashMap<String, ResourceWithRelations> = HashMap::new();
    let mut seen: HashSet<(String, Uuid)> = HashSet::new();
    let mut errors: Vec<ParamError> = Vec::new();
    let mut walk = WalkState {
        cache: &mut cache,
        seen: &mut seen,
        sideload: &mut sideload,
        role,
        principal,
    };

    let mut current = vec![Frame {
        type_name: parent_ctx.resource.name.clone(),
        records: Cow::Borrowed(parent_records),
        allowed_fields: parent_ctx.allowed_fields.clone(),
        subtree: include.clone(),
        is_root: true,
    }];

    while !current.is_empty() {
        let mut next = Vec::new();

        for frame in &current {
            for (relation_name, subtree) in frame.subtree.iter() {
                let outcome =
                    process_relation(service, frame, relation_name, subtree, &mut walk).await;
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

struct Frame<'a> {
    type_name: String,
    /// The root frame borrows the caller's records; every child frame owns
    /// rows freshly fetched via `list_by_ids`, so only the root avoids a
    /// clone of every parent record (including its arbitrary-size `data`).
    records: Cow<'a, [Record]>,
    allowed_fields: Vec<ResourceField>,
    subtree: IncludeTree,
    /// `true` only for the parent frame; child frames don't emit
    /// relationships blocks on included resources (v1 keeps `included` flat).
    is_root: bool,
}

enum StepError {
    Bad(ParamError),
    Fatal(String),
}

/// The state threaded through every `process_relation` step: a resource-
/// metadata cache, a dedup/cycle-guard set, and the accumulating result
/// (mutated each step), plus the caller's role and principal (fixed for the
/// whole walk). Bundled together so the step function stays under the
/// clippy arg-count limit.
struct WalkState<'a> {
    cache: &'a mut HashMap<String, ResourceWithRelations>,
    seen: &'a mut HashSet<(String, Uuid)>,
    sideload: &'a mut Sideload,
    role: &'a str,
    principal: Option<&'a Principal>,
}

async fn process_relation<'a>(
    service: &ResourceService,
    frame: &Frame<'a>,
    relation_name: &str,
    subtree: &IncludeTree,
    walk: &mut WalkState<'_>,
) -> Result<Option<Frame<'a>>, StepError> {
    let field = frame
        .allowed_fields
        .iter()
        .find(|f| {
            f.name == relation_name
                || f.relation().and_then(|rel| rel.name).as_deref() == Some(relation_name)
        })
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

    if !walk.cache.contains_key(target_type) {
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
        walk.cache.insert(target_type.to_owned(), loaded);
    }
    let target = &walk.cache[target_type];

    let role = walk.role;
    let perm = pick_permission(&target.permissions, role, Action::Read).ok_or_else(|| {
        StepError::Bad(bad(format!(
            "role {role:?} may not read {target_type:?} \
             — cannot include {relation_name:?}"
        )))
    })?;
    let allowed = project_fields(&target.fields, &perm.fields);

    // Always read the FK from the attribute key (`field.name`), not the
    // include path segment. Top-level aliases are remapped to field names when
    // the include tree is built, but nested segments keep their alias form
    // until resolved here.
    let attr_key = field.name.as_str();
    let mut back_pointers: Vec<(Uuid, Option<Uuid>)> = Vec::with_capacity(frame.records.len());
    let mut id_set: HashSet<Uuid> = HashSet::new();
    for record in frame.records.iter() {
        let raw = record.data.as_object().and_then(|m| m.get(attr_key));
        let fk = extract_fk(raw, record.id, attr_key);
        back_pointers.push((record.id, fk));
        if let Some(id) = fk {
            id_set.insert(id);
        }
    }

    // The target's own row scope is pushed into the query: a sideload must not
    // widen what the role can read. `None` is a scope nothing satisfies, which
    // fetches nothing while still emitting `{"data": null}` linkages below.
    let target_scope =
        match filters::filters_to_db(perm.filters.as_ref(), walk.principal, &target.fields) {
            filters::DbFilterOutcome::AllowAll => Some(Vec::new()),
            filters::DbFilterOutcome::MatchNone => None,
            filters::DbFilterOutcome::Filters(filters) => Some(filters),
        };

    let ids: Vec<Uuid> = match &target_scope {
        Some(_) => id_set.iter().copied().collect(),
        None => Vec::new(),
    };
    let loaded = service
        .db
        .list_by_ids(target_type, &ids, target_scope.as_deref().unwrap_or(&[]))
        .await
        .map_err(|e| StepError::Fatal(format!("list_by_ids {target_type:?}: {e}")))?;
    let rows_by_id: HashMap<Uuid, Record> = loaded.into_iter().map(|r| (r.id, r)).collect();

    // Root frame only — children don't re-emit relationships in v1.
    if frame.is_root {
        for (parent_id, fk) in &back_pointers {
            let linkage = match fk {
                Some(id) if rows_by_id.contains_key(id) => json!({
                    "data": { "type": target_type, "id": id.to_string() }
                }),
                _ => json!({ "data": null }),
            };
            walk.sideload
                .by_parent
                .entry(*parent_id)
                .or_default()
                .insert(relation_name.to_owned(), linkage);
        }
    }

    let mut next_records = Vec::new();
    for (id, row) in rows_by_id {
        // Already-seen records aren't re-emitted or re-followed — cycle termination.
        if walk.seen.insert((target_type.to_owned(), id)) {
            walk.sideload
                .included
                .push(to_resource_object(target_type, row.clone(), &allowed));
            next_records.push(row);
        }
    }

    if subtree.is_empty() || next_records.is_empty() {
        return Ok(None);
    }
    Ok(Some(Frame {
        type_name: target_type.to_owned(),
        records: Cow::Owned(next_records),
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

fn bad(detail: String) -> ParamError {
    ParamError {
        parameter: "include".to_owned(),
        code: codes::INVALID_INCLUDE,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::extract_fk;

    // `process_relation`/`resolve` need a real `Database`; row-filter
    // matching itself is covered by `super::filters`'s own tests. This
    // module's pure piece is FK extraction.

    #[test]
    fn extract_fk_reads_a_valid_uuid_string() {
        let id = Uuid::new_v4();
        let raw = json!(id.to_string());
        assert_eq!(extract_fk(Some(&raw), Uuid::nil(), "author"), Some(id));
    }

    #[test]
    fn extract_fk_treats_a_null_value_as_no_relation() {
        let raw = json!(null);
        assert_eq!(extract_fk(Some(&raw), Uuid::nil(), "author"), None);
    }

    #[test]
    fn extract_fk_treats_a_missing_key_as_no_relation() {
        assert_eq!(extract_fk(None, Uuid::nil(), "author"), None);
    }

    #[test]
    fn extract_fk_treats_a_non_uuid_string_as_no_relation() {
        let raw = json!("not-a-uuid");
        assert_eq!(extract_fk(Some(&raw), Uuid::nil(), "author"), None);
    }

    #[test]
    fn extract_fk_treats_an_unsupported_shape_as_no_relation() {
        let raw = json!(42);
        assert_eq!(extract_fk(Some(&raw), Uuid::nil(), "author"), None);
    }
}
