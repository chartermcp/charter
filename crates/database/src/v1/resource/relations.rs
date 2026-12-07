//! Existence checks and set-sync for `relation`-typed fields.
//! Soft-delete cascade / restrict for inbound local-FK relations.

use std::collections::{HashMap, HashSet};

use crate::db::{
    Cardinality, Database, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, FieldKind, FieldRow, OnDelete, Record,
    ResourceField, Resources, Transaction, TransactionExt, junction_fk_keys, junction_source_key, junction_table_name,
    junction_target_key, safe_table_name, self_edge_ordered_ids,
};
use crate::registry::authz::pick_permission;
use crate::registry::relation_provision::resolve_inverse_fk_name;
use kernel::validation::{ValidationErrors, Validator};
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Hard cap on soft-deleted dependents in one parent DELETE (cycle-safe fan-out).
pub(super) const CASCADE_FANOUT_LIMIT: usize = 10_000;

/// A dependent row that must soft-delete with its parent under `onDelete=cascade`.
#[derive(Debug, Clone)]
pub(super) struct CascadeVictim {
    pub resource: String,
    pub record: Record,
}

/// Why planning a parent delete failed before any row was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum OnDeletePlanError {
    /// `onDelete=restrict` and at least one live child points at the parent.
    Restricted {
        parent_resource: String,
        child_resource: String,
        child_field: String,
    },
    /// Cascade walk would soft-delete more than [`CASCADE_FANOUT_LIMIT`] rows.
    FanoutLimit { limit: usize },
    /// Registry / database lookup failed while discovering dependents.
    Internal { detail: String },
}

/// Reject any relation value whose target row is missing or soft-deleted.
pub(super) async fn ensure_relations(
    db: &dyn Database,
    fields: &[ResourceField],
    attrs: &Map<String, Value>,
) -> Result<(), ValidationErrors> {
    let mut v = Validator::new();
    let mut by_target: HashMap<String, Vec<(String, Uuid)>> = HashMap::new();

    for field in fields {
        let Some(rel) = field.relation() else {
            continue;
        };
        let Some(raw) = attrs.get(&field.name) else {
            continue;
        };
        if raw.is_null() {
            continue;
        }
        for id in relation_ids(raw) {
            by_target
                .entry(rel.resource.clone())
                .or_default()
                .push((field.name.clone(), id));
        }
    }

    for (target, refs) in by_target {
        let unique: Vec<Uuid> = refs
            .iter()
            .map(|(_, id)| *id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        // Unscoped on purpose: a relation target has to exist whether or not the
        // writer can read it. The cost is that a creator can learn whether a
        // given UUID exists in the target resource, which is accepted because
        // ids are unguessable.
        let found = match db.list_by_ids(&target, &unique, &[]).await {
            Ok(rows) => rows.into_iter().map(|r| r.id).collect::<HashSet<_>>(),
            Err(err) => {
                tracing::error!(error = %err, resource = %target, "relation target lookup failed");
                for (name, _) in &refs {
                    v.push(
                        name,
                        "invalid_relation",
                        format!("could not verify related `{target}` row"),
                    );
                }
                continue;
            }
        };
        for (name, id) in refs {
            if !found.contains(&id) {
                v.push(
                    name,
                    "invalid_relation",
                    format!("related `{target}` row `{id}` does not exist"),
                );
            }
        }
    }

    v.finish()
}

/// Apply one-to-many / many-to-many membership after the parent row exists.
#[expect(clippy::too_many_arguments)]
pub(super) async fn sync_relation_sets(
    db: &dyn Database,
    resources: &Resources,
    source_resource: &str,
    source_id: Uuid,
    fields: &[ResourceField],
    virtuals: &Map<String, Value>,
    actor: Option<&crate::v1::actor::Actor>,
) -> Result<(), ValidationErrors> {
    let mut v = Validator::new();
    for field in fields {
        let Some(rel) = field.relation() else {
            continue;
        };
        let Some(raw) = virtuals.get(&field.name) else {
            continue;
        };
        let ids = relation_ids(raw);
        match rel.cardinality {
            Cardinality::OneToMany => {
                if let Err(msg) =
                    sync_one_to_many(db, resources, source_resource, source_id, &rel.resource, &ids, actor).await
                {
                    v.push(&field.name, "invalid_relation", msg);
                }
            }
            Cardinality::ManyToMany => {
                if let Err(msg) =
                    sync_many_to_many(db, resources, source_resource, source_id, &rel.resource, &ids, actor).await
                {
                    v.push(&field.name, "invalid_relation", msg);
                }
            }
            Cardinality::ManyToOne | Cardinality::OneToOne | Cardinality::Unknown(_) => {}
        }
    }
    v.finish()
}

#[expect(clippy::too_many_arguments)]
async fn sync_one_to_many(
    db: &dyn Database,
    resources: &Resources,
    parent_resource: &str,
    parent_id: Uuid,
    child_resource: &str,
    desired: &[Uuid],
    actor: Option<&crate::v1::actor::Actor>,
) -> Result<(), String> {
    let Some(actor) = actor else {
        return Err(format!(
            "updating `{child_resource}` through a one-to-many relation requires an authenticated actor"
        ));
    };
    let child_loaded = resources
        .find(child_resource)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("child resource `{child_resource}` does not exist"))?;
    let child_ctx = crate::v1::authorize_for_actor(&child_loaded, actor, crate::v1::context::Action::Update).map_err(
        |e| match e {
            crate::v1::AuthorizeError::NoPermission { role } => {
                format!("role `{role}` may not update `{child_resource}` — cannot sync one-to-many")
            }
            crate::v1::AuthorizeError::NoRole => "an authenticated role is required to sync one-to-many".to_owned(),
            crate::v1::AuthorizeError::ReadOnly => {
                format!("`{child_resource}` is read-only — cannot sync one-to-many")
            }
            crate::v1::AuthorizeError::NotFound => {
                format!("child resource `{child_resource}` is not available")
            }
        },
    )?;
    let child_scope: &[DbFilter] = match &child_ctx.row_scope {
        crate::v1::context::RowScope::AllowAll => &[],
        crate::v1::context::RowScope::MatchNone => {
            return Err(format!(
                "role `{}` has no visible `{child_resource}` rows — cannot sync one-to-many",
                child_ctx.role
            ));
        }
        crate::v1::context::RowScope::Filters(filters) => filters.as_slice(),
    };

    let fk = resolve_inverse_fk_name(resources, parent_resource, child_resource)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("could not resolve inverse FK for `{child_resource}`"))?;

    let desired_set: HashSet<Uuid> = desired.iter().copied().collect();
    let current = list_children_by_fk(db, child_resource, &fk, parent_id, child_scope).await?;
    let current_ids: HashSet<Uuid> = current.iter().map(|r| r.id).collect();

    // Only unlink children the caller can also Read — GET hydrates a Read-scoped
    // id array, so treating that as a full replace must not detach hidden rows.
    let (read_blocked, read_scope) =
        related_read_scope(resources, child_resource, &child_ctx.role, Some(actor)).await?;
    let unlinkable: Vec<Record> = if read_blocked {
        Vec::new()
    } else {
        let mut unlink_scope = child_scope.to_vec();
        unlink_scope.extend(read_scope);
        list_children_by_fk(db, child_resource, &fk, parent_id, &unlink_scope).await?
    };

    // Validate every attach before mutating so a steal/missing-row failure
    // cannot leave earlier unlinks or attaches half-applied.
    let mut to_attach: Vec<(Uuid, Map<String, Value>)> = Vec::new();
    for id in desired {
        if current_ids.contains(id) {
            continue;
        }
        let Some(child) = db
            .get(child_resource, *id, child_scope)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Err(format!(
                "related `{child_resource}` row `{id}` does not exist or is outside your scope"
            ));
        };
        // Only attach unassigned children — never steal a row owned by another parent.
        let existing_fk = child.data.get(&fk).and_then(Value::as_str).filter(|s| !s.is_empty());
        if let Some(owner) = existing_fk
            && owner != parent_id.to_string()
        {
            return Err(format!(
                "related `{child_resource}` row `{id}` already belongs to another parent"
            ));
        }
        let mut data = match child.data {
            Value::Object(map) => map,
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => Map::new(),
        };
        data.insert(fk.clone(), Value::String(parent_id.to_string()));
        to_attach.push((*id, data));
    }

    for child in &unlinkable {
        if !desired_set.contains(&child.id) {
            let mut data = match &child.data {
                Value::Object(map) => map.clone(),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => Map::new(),
            };
            data.insert(fk.clone(), Value::Null);
            db.update(child_resource, child.id, &Value::Object(data), child_scope)
                .await
                .map_err(|e| e.to_string())?;
        }
    }

    for (id, data) in to_attach {
        db.update(child_resource, id, &Value::Object(data), child_scope)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[expect(clippy::too_many_arguments)]
async fn sync_many_to_many(
    db: &dyn Database,
    resources: &Resources,
    source_resource: &str,
    source_id: Uuid,
    target_resource: &str,
    desired: &[Uuid],
    actor: Option<&crate::v1::actor::Actor>,
) -> Result<(), String> {
    let Some(actor) = actor else {
        return Err(format!(
            "updating `{target_resource}` links through a many-to-many relation requires an authenticated actor"
        ));
    };
    let role = actor
        .role
        .as_deref()
        .ok_or_else(|| "an authenticated role is required to sync many-to-many".to_owned())?;
    let (read_blocked, read_scope) = related_read_scope(resources, target_resource, role, Some(actor)).await?;

    let table = junction_table_name(source_resource, target_resource);
    let self_relation = source_resource == target_resource;
    let desired_set: HashSet<Uuid> = desired
        .iter()
        .copied()
        .filter(|id| !(self_relation && *id == source_id))
        .collect();

    let existing = list_junction_neighbors(db, source_resource, target_resource, source_id).await?;
    let existing_ids: HashSet<Uuid> = existing.iter().map(|n| n.other_id).collect();
    // When Read is blocked, every existing link is treated as hidden (same as
    // O2M skipping unlinks) so a GET→PUT with an empty hydrated array succeeds.
    let visible: HashSet<Uuid> = if read_blocked || existing.is_empty() {
        HashSet::new()
    } else {
        let ids: Vec<Uuid> = existing.iter().map(|n| n.other_id).collect();
        db.list_by_ids(target_resource, &ids, &read_scope)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| r.id)
            .collect()
    };

    // Authorize every new link under Read scope before mutating membership.
    let to_add: Vec<Uuid> = desired_set
        .iter()
        .copied()
        .filter(|id| !existing_ids.contains(id))
        .collect();
    if !to_add.is_empty() {
        if read_blocked {
            return Err(format!(
                "role `{role}` may not read `{target_resource}` — cannot add many-to-many links"
            ));
        }
        let found = db
            .list_by_ids(target_resource, &to_add, &read_scope)
            .await
            .map_err(|e| e.to_string())?;
        let found_ids: HashSet<Uuid> = found.into_iter().map(|r| r.id).collect();
        for id in &to_add {
            if !found_ids.contains(id) {
                return Err(format!(
                    "related `{target_resource}` row `{id}` does not exist or is outside your scope"
                ));
            }
        }
    }

    for neighbor in &existing {
        if desired_set.contains(&neighbor.other_id) {
            continue;
        }
        if !visible.contains(&neighbor.other_id) {
            // Preserve links the caller could not see on GET.
            continue;
        }
        db.delete(&table, neighbor.edge.id, &[])
            .await
            .map_err(|e| e.to_string())?;
    }

    let source_key = junction_source_key(source_resource, target_resource);
    let target_key = junction_target_key(source_resource, target_resource);
    for id in to_add {
        let data = if self_relation {
            let (a, b) = self_edge_ordered_ids(source_id, id);
            json!({
                "a_id": a.to_string(),
                "b_id": b.to_string(),
            })
        } else {
            json!({
                source_key.clone(): source_id.to_string(),
                target_key.clone(): id.to_string(),
            })
        };
        db.insert(&table, &data).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn list_children_by_fk(
    db: &dyn Database,
    table: &str,
    fk_field: &str,
    parent_id: Uuid,
    scope: &[DbFilter],
) -> Result<Vec<Record>, String> {
    let mut filters = vec![DbFilter {
        field: fk_field.to_owned(),
        op: DbFilterOp::Eq,
        value: DbFilterValue::Text(parent_id.to_string()),
        kind: FieldKind::Text,
        column: None,
        relation: None,
        ref_table: None,
        or_group: None,
    }];
    filters.extend(scope.iter().cloned());
    list_all_matching(db, table, filters).await
}

/// Hard cap so include/sync loads cannot page without bound.
const LIST_ALL_MATCHING_CAP: i64 = 10_000;

async fn list_all_matching(db: &dyn Database, table: &str, filters: Vec<DbFilter>) -> Result<Vec<Record>, String> {
    const PAGE: i64 = 1_000;
    let mut offset = 0_i64;
    let mut all = Vec::new();
    loop {
        let page = db
            .list(
                table,
                &DbListQuery {
                    filters: filters.clone(),
                    sort: None,
                    limit: PAGE,
                    offset,
                },
            )
            .await
            .map_err(|e| e.to_string())?;
        let n = i64::try_from(page.len()).unwrap_or(i64::MAX);
        all.extend(page);
        if n < PAGE || i64::try_from(all.len()).unwrap_or(i64::MAX) >= LIST_ALL_MATCHING_CAP {
            break;
        }
        offset += PAGE;
    }
    Ok(all)
}

/// Children whose FK is in `parent_ids`, grouped by parent UUID.
async fn list_children_by_fk_in(
    db: &dyn Database,
    table: &str,
    fk_field: &str,
    parent_ids: &[Uuid],
    scope: &[DbFilter],
) -> Result<HashMap<Uuid, Vec<Record>>, String> {
    let mut out: HashMap<Uuid, Vec<Record>> = HashMap::new();
    for id in parent_ids {
        out.insert(*id, Vec::new());
    }
    if parent_ids.is_empty() {
        return Ok(out);
    }
    let mut filters = vec![DbFilter {
        field: fk_field.to_owned(),
        op: DbFilterOp::In,
        value: DbFilterValue::List(parent_ids.iter().map(Uuid::to_string).collect()),
        kind: FieldKind::Text,
        column: None,
        relation: None,
        ref_table: None,
        or_group: None,
    }];
    filters.extend(scope.iter().cloned());
    let rows = list_all_matching(db, table, filters).await?;
    for row in rows {
        let Some(parent) = row
            .data
            .get(fk_field)
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok())
        else {
            continue;
        };
        out.entry(parent).or_default().push(row);
    }
    Ok(out)
}

struct JunctionNeighbor {
    edge: Record,
    other_id: Uuid,
}

/// Edges incident on `source_id`. Self many-to-many looks up both `a_id` and
/// `b_id` so a link written from either side is visible to the other.
async fn list_junction_neighbors(
    db: &dyn Database,
    source_resource: &str,
    target_resource: &str,
    source_id: Uuid,
) -> Result<Vec<JunctionNeighbor>, String> {
    let mut by_source = list_junction_neighbors_batch(db, source_resource, target_resource, &[source_id]).await?;
    Ok(by_source.remove(&source_id).unwrap_or_default())
}

/// Junction edges for many parents in one or two queries, grouped by source id.
async fn list_junction_neighbors_batch(
    db: &dyn Database,
    source_resource: &str,
    target_resource: &str,
    source_ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<JunctionNeighbor>>, String> {
    let mut out: HashMap<Uuid, Vec<JunctionNeighbor>> = HashMap::new();
    for id in source_ids {
        out.insert(*id, Vec::new());
    }
    if source_ids.is_empty() {
        return Ok(out);
    }
    let table = junction_table_name(source_resource, target_resource);
    if source_resource == target_resource {
        let (a_key, b_key) = junction_fk_keys(source_resource, target_resource);
        let as_a = list_children_by_fk_in(db, &table, &a_key, source_ids, &[]).await?;
        let as_b = list_children_by_fk_in(db, &table, &b_key, source_ids, &[]).await?;
        let mut seen_edges: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
        for (source_id, edges) in as_a {
            for edge in edges {
                if !seen_edges.entry(source_id).or_default().insert(edge.id) {
                    continue;
                }
                let Some(other) = edge
                    .data
                    .get(&b_key)
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok())
                else {
                    continue;
                };
                out.entry(source_id)
                    .or_default()
                    .push(JunctionNeighbor { edge, other_id: other });
            }
        }
        for (source_id, edges) in as_b {
            for edge in edges {
                if !seen_edges.entry(source_id).or_default().insert(edge.id) {
                    continue;
                }
                let Some(other) = edge
                    .data
                    .get(&a_key)
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok())
                else {
                    continue;
                };
                out.entry(source_id)
                    .or_default()
                    .push(JunctionNeighbor { edge, other_id: other });
            }
        }
        return Ok(out);
    }

    let source_key = junction_source_key(source_resource, target_resource);
    let target_key = junction_target_key(source_resource, target_resource);
    let by_source = list_children_by_fk_in(db, &table, &source_key, source_ids, &[]).await?;
    for (source_id, edges) in by_source {
        for edge in edges {
            let Some(other_id) = edge
                .data
                .get(&target_key)
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
            else {
                continue;
            };
            out.entry(source_id)
                .or_default()
                .push(JunctionNeighbor { edge, other_id });
        }
    }
    Ok(out)
}

/// Access used when stamping to-many ids onto lifecycle `before` / `after`.
///
/// Always unscoped: SSE and webhook filters need junction facts even when the
/// writer cannot Read the related resource (e.g. Pocket `parser` vs `tags`).
#[must_use]
pub(super) const fn lifecycle_membership_access() -> (bool, &'static [DbFilter]) {
    (false, &[])
}

/// Related ids for include attribute hydration (O2M / M2M).
#[expect(clippy::too_many_arguments)]
pub(super) async fn related_ids_for_field(
    db: &dyn Database,
    resources: &Resources,
    source_resource: &str,
    source_id: Uuid,
    field: &ResourceField,
    scope: &[DbFilter],
    blocked: bool,
) -> Result<Vec<Uuid>, String> {
    if blocked {
        return Ok(Vec::new());
    }
    let Some(rel) = field.relation() else {
        return Ok(Vec::new());
    };
    match rel.cardinality {
        Cardinality::OneToMany => {
            let fk = resolve_inverse_fk_name(resources, source_resource, &rel.resource)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "missing inverse FK".to_owned())?;
            let rows = list_children_by_fk(db, &rel.resource, &fk, source_id, scope).await?;
            Ok(rows.into_iter().map(|r| r.id).collect())
        }
        Cardinality::ManyToMany => {
            let neighbors = list_junction_neighbors(db, source_resource, &rel.resource, source_id).await?;
            let target_ids: Vec<Uuid> = neighbors.into_iter().map(|n| n.other_id).collect();
            if target_ids.is_empty() {
                return Ok(Vec::new());
            }
            let rows = db
                .list_by_ids(&rel.resource, &target_ids, scope)
                .await
                .map_err(|e| e.to_string())?;
            Ok(rows.into_iter().map(|r| r.id).collect())
        }
        Cardinality::ManyToOne | Cardinality::OneToOne | Cardinality::Unknown(_) => Ok(Vec::new()),
    }
}

/// Load related records for a to-many include.
#[expect(clippy::too_many_arguments)]
pub(super) async fn load_to_many_records(
    db: &dyn Database,
    resources: &Resources,
    source_resource: &str,
    source_ids: &[Uuid],
    field: &ResourceField,
    target_fields: &[String],
    scope: &[DbFilter],
    blocked: bool,
) -> Result<HashMap<Uuid, Vec<Record>>, String> {
    let Some(rel) = field.relation() else {
        return Ok(HashMap::new());
    };
    let mut out: HashMap<Uuid, Vec<Record>> = HashMap::new();
    if blocked {
        for source_id in source_ids {
            out.insert(*source_id, Vec::new());
        }
        return Ok(out);
    }
    match rel.cardinality {
        Cardinality::OneToMany => {
            let fk = resolve_inverse_fk_name(resources, source_resource, &rel.resource)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "missing inverse FK".to_owned())?;
            let mut by_parent = list_children_by_fk_in(db, &rel.resource, &fk, source_ids, scope).await?;
            for source_id in source_ids {
                let mut rows = by_parent.remove(source_id).unwrap_or_default();
                project_records(&mut rows, target_fields);
                out.insert(*source_id, rows);
            }
        }
        Cardinality::ManyToMany => {
            let neighbors_by_source =
                list_junction_neighbors_batch(db, source_resource, &rel.resource, source_ids).await?;
            let all_target_ids: Vec<Uuid> = neighbors_by_source
                .values()
                .flat_map(|ns| ns.iter().map(|n| n.other_id))
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let targets_by_id: HashMap<Uuid, Record> = if all_target_ids.is_empty() {
                HashMap::new()
            } else {
                db.list_by_ids(&rel.resource, &all_target_ids, scope)
                    .await
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|r| (r.id, r))
                    .collect()
            };
            for source_id in source_ids {
                let neighbors = neighbors_by_source.get(source_id).map_or(&[][..], Vec::as_slice);
                let mut rows: Vec<Record> = neighbors
                    .iter()
                    .filter_map(|n| targets_by_id.get(&n.other_id).cloned())
                    .collect();
                project_records(&mut rows, target_fields);
                out.insert(*source_id, rows);
            }
        }
        Cardinality::ManyToOne | Cardinality::OneToOne | Cardinality::Unknown(_) => {}
    }
    Ok(out)
}

/// Resolve Read scope for a related resource for the given role/actor.
pub(super) async fn related_read_scope(
    resources: &Resources,
    target: &str,
    role: &str,
    actor: Option<&crate::v1::actor::Actor>,
) -> Result<(bool, Vec<DbFilter>), String> {
    let loaded = resources
        .find(target)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("related resource `{target}` does not exist"))?;
    let Some(perm) = pick_permission(&loaded.permissions, role, crate::v1::context::Action::Read) else {
        if let Some(actor) = actor
            && let Some(ctx) = crate::v1::auth_users_self_read_context(&loaded, actor.user_id, role)
        {
            return Ok(match ctx.row_scope {
                crate::v1::RowScope::Filters(filters) => (false, filters),
                crate::v1::RowScope::AllowAll => (false, Vec::new()),
                crate::v1::RowScope::MatchNone => (true, Vec::new()),
            });
        }
        return Ok((true, Vec::new()));
    };
    Ok(
        match super::filters::filters_to_db(perm.filters.as_ref(), actor, &loaded.fields) {
            super::filters::DbFilterOutcome::AllowAll => (false, Vec::new()),
            super::filters::DbFilterOutcome::MatchNone => (true, Vec::new()),
            super::filters::DbFilterOutcome::Filters(filters) => (false, filters),
        },
    )
}

fn project_records(rows: &mut [Record], fields: &[String]) {
    if fields.is_empty() {
        return;
    }
    for row in rows {
        if let Value::Object(map) = &mut row.data {
            map.retain(|k, _| fields.iter().any(|f| f == k));
        }
    }
}

fn relation_ids(raw: &Value) -> Vec<Uuid> {
    match raw {
        Value::String(s) => Uuid::parse_str(s).ok().into_iter().collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|s| Uuid::parse_str(s).ok())
            .collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => Vec::new(),
    }
}

/// Soft-delete `parent_id` and apply inbound `onDelete` policies in one
/// transaction: lock the parent with the caller's delete `parent_scope`
/// (`FOR UPDATE`), soft-delete that parent under the same scope, then cascade
/// to dependents and commit. Empty child row-scope — the parent delete is the
/// authorization for dependents.
///
/// Isolation is Postgres `READ COMMITTED` (the default). The parent soft-delete
/// `UPDATE` re-ANDs the full `parent_scope` — including `refTable` / `_or` /
/// relation-membership `EXISTS` atoms — so those predicates are re-evaluated
/// against committed membership state at write time, matching `db.delete`.
/// `FOR UPDATE` alone cannot freeze other tables. The scoped parent write runs
/// **before** cascade so a self-FK / bidirectional cycle cannot soft-delete the
/// root with an unscoped bulk `UPDATE` and skip the scope check; the root is
/// already in the visited set, so cascade never treats it as a new victim.
///
/// Returns `(false, _)` when the parent row was already gone or no longer
/// matches `parent_scope` (same 404 as a scoped `DELETE`). Cascade victims
/// are returned for ledger / webhook fan-out after commit.
pub(super) async fn soft_delete_with_on_delete(
    db: &dyn Database,
    parent_resource: &str,
    parent_id: Uuid,
    parent_scope: &[DbFilter],
) -> Result<(bool, Vec<CascadeVictim>), OnDeletePlanError> {
    soft_delete_with_on_delete_limited(db, parent_resource, parent_id, parent_scope, CASCADE_FANOUT_LIMIT).await
}

/// Same as [`soft_delete_with_on_delete`], with an explicit fan-out cap (tests
/// use a small limit without inserting ten thousand rows).
pub(super) async fn soft_delete_with_on_delete_limited(
    db: &dyn Database,
    parent_resource: &str,
    parent_id: Uuid,
    parent_scope: &[DbFilter],
    fanout_limit: usize,
) -> Result<(bool, Vec<CascadeVictim>), OnDeletePlanError> {
    // Built-in `auth_users` is read-only and backed by `metadata_users` — never
    // a soft-delete cascade source (authorize already refuses Delete; this is
    // defense in depth for any direct caller).
    if crate::registry::auth_users::is_auth_users(parent_resource) {
        return Err(OnDeletePlanError::Internal {
            detail: "auth_users is read-only and cannot be soft-deleted".to_owned(),
        });
    }

    let mut tx = db.begin().await.map_err(|err| OnDeletePlanError::Internal {
        detail: err.to_string(),
    })?;

    if !lock_live_parent(&mut *tx, parent_resource, parent_id, parent_scope).await? {
        // Already soft-deleted, or a concurrent write moved it out of scope.
        return Ok((false, Vec::new()));
    }

    // Soft-delete the root under the caller's full scope while it is certainly
    // live (FOR UPDATE held). Zero rows ⇒ membership / `refTable` race took it
    // out of scope — abort before any cascade write. Doing this before cascade
    // means a self-FK or A↔B cycle cannot soft-delete the root via an unscoped
    // bulk UPDATE and skip this check.
    if !soft_delete_parent_in_tx(&mut *tx, parent_resource, parent_id, parent_scope).await? {
        return Ok((false, Vec::new()));
    }

    let mut cascade = Vec::new();
    let mut visited: HashSet<(String, Uuid)> = HashSet::new();
    // Root is already soft-deleted and marked visited so cascade terminates on
    // cycles without touching it again (bulk UPDATE also skips deleted_at).
    visited.insert((parent_resource.to_owned(), parent_id));
    let mut queue: Vec<(String, Uuid)> = vec![(parent_resource.to_owned(), parent_id)];

    while let Some((resource, id)) = queue.pop() {
        apply_on_delete_for_node(
            &mut *tx,
            &resource,
            id,
            fanout_limit,
            &mut visited,
            &mut cascade,
            &mut queue,
        )
        .await?;
    }

    // Re-scan every visited node (root + cascade victims) until a pass finds no
    // new dependents. Catches concurrent inserts that pointed at an already-
    // walked child while this transaction was still walking siblings.
    stabilize_on_delete(&mut *tx, fanout_limit, &mut visited, &mut cascade).await?;

    tx.commit().await.map_err(|err| OnDeletePlanError::Internal {
        detail: err.to_string(),
    })?;
    Ok((true, cascade))
}

#[expect(clippy::too_many_arguments)]
async fn apply_on_delete_for_node(
    tx: &mut dyn Transaction,
    parent_resource: &str,
    parent_id: Uuid,
    fanout_limit: usize,
    visited: &mut HashSet<(String, Uuid)>,
    cascade: &mut Vec<CascadeVictim>,
    queue: &mut Vec<(String, Uuid)>,
) -> Result<(), OnDeletePlanError> {
    if crate::registry::auth_users::is_auth_users(parent_resource) {
        return Ok(());
    }
    let inbound = inbound_local_fk_fields_tx(tx, parent_resource).await?;
    for field in inbound {
        let Some(rel) = field.relation() else {
            continue;
        };
        if !rel.cardinality.stores_local_fk() {
            continue;
        }
        let child_resources = resources_binding_field_tx(tx, field.id).await?;
        for child_resource in child_resources {
            // Never cascade into or restrict against built-in `auth_users`.
            if crate::registry::auth_users::is_auth_users(&child_resource) {
                continue;
            }
            match &rel.on_delete {
                OnDelete::Restrict => {
                    if child_exists_in_tx(tx, &child_resource, &field.name, parent_id).await? {
                        return Err(OnDeletePlanError::Restricted {
                            parent_resource: parent_resource.to_owned(),
                            child_resource,
                            child_field: field.name.clone(),
                        });
                    }
                }
                OnDelete::None | OnDelete::Unknown(_) => {}
                OnDelete::Cascade => {
                    cascade_children_of(
                        tx,
                        parent_resource,
                        parent_id,
                        &child_resource,
                        &field.name,
                        fanout_limit,
                        visited,
                        cascade,
                        queue,
                    )
                    .await?;
                }
            }
        }
    }
    Ok(())
}

#[expect(clippy::too_many_arguments)]
async fn cascade_children_of(
    tx: &mut dyn Transaction,
    _parent_resource: &str,
    parent_id: Uuid,
    child_resource: &str,
    fk_field: &str,
    fanout_limit: usize,
    visited: &mut HashSet<(String, Uuid)>,
    cascade: &mut Vec<CascadeVictim>,
    queue: &mut Vec<(String, Uuid)>,
) -> Result<(), OnDeletePlanError> {
    let remaining = fanout_limit.saturating_sub(cascade.len());
    if remaining == 0 {
        if child_exists_in_tx(tx, child_resource, fk_field, parent_id).await? {
            return Err(OnDeletePlanError::FanoutLimit { limit: fanout_limit });
        }
        return Ok(());
    }
    // Soft-delete one past the budget so a full page means the cap would be
    // exceeded (silent truncation at exactly `remaining` is not enough).
    let deleted = bulk_soft_delete_by_fk_in_tx(tx, child_resource, fk_field, parent_id, remaining + 1).await?;
    if deleted.len() > remaining {
        return Err(OnDeletePlanError::FanoutLimit { limit: fanout_limit });
    }
    for child in deleted {
        let child_id = child.id;
        // Already-seen ids (the scoped soft-deleted root, or a prior cascade
        // victim) end the walk — self-FK and A↔B one-to-one cycles terminate
        // here; the root is never listed as its own cascade victim.
        if !visited.insert((child_resource.to_owned(), child_id)) {
            continue;
        }
        cascade.push(CascadeVictim {
            resource: child_resource.to_owned(),
            record: child,
        });
        queue.push((child_resource.to_owned(), child_id));
    }
    Ok(())
}

/// Re-check inbound FKs on every visited node until a full pass adds nothing.
/// Enforces cascade and restrict at every level against rows committed after
/// that node was first walked.
async fn stabilize_on_delete(
    tx: &mut dyn Transaction,
    fanout_limit: usize,
    visited: &mut HashSet<(String, Uuid)>,
    cascade: &mut Vec<CascadeVictim>,
) -> Result<(), OnDeletePlanError> {
    // Bound passes by the fan-out cap: each productive pass soft-deletes at
    // least one new victim (or errors). Prevents an infinite loop if something
    // pathological keeps inserting into this open transaction's snapshot.
    for _ in 0..=fanout_limit {
        let cascade_before = cascade.len();
        let visited_before = visited.len();
        let nodes: Vec<(String, Uuid)> = visited.iter().cloned().collect();
        let mut queue = Vec::new();
        for (resource, id) in nodes {
            apply_on_delete_for_node(tx, &resource, id, fanout_limit, visited, cascade, &mut queue).await?;
        }
        while let Some((resource, id)) = queue.pop() {
            apply_on_delete_for_node(tx, &resource, id, fanout_limit, visited, cascade, &mut queue).await?;
        }
        if cascade.len() == cascade_before && visited.len() == visited_before {
            return Ok(());
        }
    }
    Err(OnDeletePlanError::FanoutLimit { limit: fanout_limit })
}

async fn lock_live_parent(
    tx: &mut dyn Transaction,
    table: &str,
    id: Uuid,
    scope: &[DbFilter],
) -> Result<bool, OnDeletePlanError> {
    tx.lock_live_scoped(table, id, scope)
        .await
        .map_err(|err| OnDeletePlanError::Internal {
            detail: err.to_string(),
        })
}

/// Soft-delete the parent with the caller's full delete `scope` and-ed into the
/// `UPDATE` (same path as `db.delete`). Returns `false` when zero rows match
/// (no longer in scope — membership / `refTable` race after the lock).
async fn soft_delete_parent_in_tx(
    tx: &mut dyn Transaction,
    table: &str,
    id: Uuid,
    scope: &[DbFilter],
) -> Result<bool, OnDeletePlanError> {
    tx.soft_delete_scoped(table, id, scope)
        .await
        .map_err(|err| OnDeletePlanError::Internal {
            detail: err.to_string(),
        })
}

/// Soft-delete up to `limit` live rows whose `fk_field` equals `parent_id`.
/// Callers pass `remaining_budget + 1` so a full result means the fan-out cap
/// would be exceeded.
///
/// `deleted_at IS NULL` and the FK predicate sit on the `UPDATE` itself (not
/// only inside the limiting subquery) so READ COMMITTED rechecks them after a
/// row-lock wait — a child reparented or soft-deleted concurrently is skipped.
async fn bulk_soft_delete_by_fk_in_tx(
    tx: &mut dyn Transaction,
    table: &str,
    fk_field: &str,
    parent_id: Uuid,
    limit: usize,
) -> Result<Vec<Record>, OnDeletePlanError> {
    let t = safe_table_name(table);
    let fk = require_safe_json_key(fk_field)?;
    let limit_i64 = i64::try_from(limit).map_err(|_| OnDeletePlanError::Internal {
        detail: "cascade fan-out limit does not fit in i64".to_owned(),
    })?;
    tx.query_as::<Record>(
        &format!(
            r#"WITH updated AS (
                   UPDATE "{t}" SET deleted_at = now()
                   WHERE deleted_at IS NULL
                     AND (data->>'{fk}') = $1
                     AND id IN (
                       SELECT id FROM "{t}"
                       WHERE deleted_at IS NULL AND (data->>'{fk}') = $1
                       ORDER BY id
                       LIMIT {limit_i64}
                     )
                   RETURNING *
               )
               SELECT to_jsonb(updated) FROM updated"#
        ),
        &[json!(parent_id.to_string())],
    )
    .await
    .map_err(|err| OnDeletePlanError::Internal {
        detail: err.to_string(),
    })
}

async fn child_exists_in_tx(
    tx: &mut dyn Transaction,
    table: &str,
    fk_field: &str,
    parent_id: Uuid,
) -> Result<bool, OnDeletePlanError> {
    let t = safe_table_name(table);
    let fk = require_safe_json_key(fk_field)?;
    let rows = tx
        .execute(
            &format!(
                r#"SELECT to_jsonb(id) FROM "{t}"
                   WHERE deleted_at IS NULL AND (data->>'{fk}') = $1
                   LIMIT 1"#
            ),
            &[json!(parent_id.to_string())],
        )
        .await
        .map_err(|err| OnDeletePlanError::Internal {
            detail: err.to_string(),
        })?;
    Ok(!rows.is_empty())
}

async fn inbound_local_fk_fields_tx(
    tx: &mut dyn Transaction,
    parent_resource: &str,
) -> Result<Vec<FieldRow>, OnDeletePlanError> {
    tx.query_as::<FieldRow>(
        "SELECT to_jsonb(f) FROM metadata_fields f
         WHERE f.field_type = 'relation'
           AND f.relations->>'resource' = $1
         ORDER BY f.name",
        &[json!(parent_resource)],
    )
    .await
    .map_err(|err| OnDeletePlanError::Internal {
        detail: err.to_string(),
    })
}

async fn resources_binding_field_tx(
    tx: &mut dyn Transaction,
    field_id: Uuid,
) -> Result<Vec<String>, OnDeletePlanError> {
    tx.query_as::<String>(
        "SELECT to_jsonb(r.name) FROM metadata_resources r
         JOIN metadata_resource_fields rf ON rf.resource_id = r.id
         WHERE rf.field_id = $1::uuid
         ORDER BY r.name",
        &[json!(field_id)],
    )
    .await
    .map_err(|err| OnDeletePlanError::Internal {
        detail: err.to_string(),
    })
}

fn require_safe_json_key(key: &str) -> Result<&str, OnDeletePlanError> {
    // Same rule as `db::list_query::is_safe_field_name` (private to `db`).
    let safe = key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && key.chars().skip(1).all(|c| c.is_ascii_alphanumeric() || c == '_');
    if safe {
        Ok(key)
    } else {
        Err(OnDeletePlanError::Internal {
            detail: format!("invalid JSON key `{key}`"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CASCADE_FANOUT_LIMIT, OnDeletePlanError, lifecycle_membership_access, soft_delete_with_on_delete_limited,
    };
    use crate::db::{
        AttachField, CreateField, CreateResource, Database, DbColumn, DbFilter, DbFilterOp, DbFilterValue,
        DbRefTableSubquery, FieldKind, Fields, Manager, ResourceFields, Resources, database_for_pool,
    };
    use serde_json::json;
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use uuid::Uuid;

    /// Wait until some session is blocked on a lock (cascade UPDATE waiting on
    /// the held child row). Times out so a stuck test fails loudly.
    async fn wait_for_ungranted_lock(pool: &sqlx::PgPool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let waiting: i64 = sqlx::query_scalar("SELECT count(*)::bigint FROM pg_locks WHERE NOT granted")
                .fetch_one(pool)
                .await
                .expect("pg_locks");
            if waiting > 0 {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for cascade UPDATE to block on child FOR UPDATE"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn lifecycle_membership_ignores_writer_related_read_scope() {
        // related_read_scope would block a role with no Read on the related
        // resource; lifecycle hydrate must not.
        let (blocked, scope) = lifecycle_membership_access();
        assert!(!blocked);
        assert_eq!(scope.len(), 0);
    }

    #[test]
    fn fanout_limit_constant_matches_prior_list_cap() {
        // Discovery used to stop at LIST_ALL_MATCHING_CAP with no overflow signal.
        // The cascade path must treat that same magnitude as an error budget, not
        // a silent truncation point.
        assert_eq!(CASCADE_FANOUT_LIMIT, 10_000);
    }

    #[tokio::test]
    async fn auth_users_cannot_be_cascade_source() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        let err = soft_delete_with_on_delete_limited(
            db.as_ref(),
            crate::registry::auth_users::RESOURCE_NAME,
            Uuid::nil(),
            &[],
            10,
        )
        .await
        .expect_err("auth_users is never a cascade source");
        assert!(
            matches!(err, OnDeletePlanError::Internal { ref detail } if detail.contains("auth_users")),
            "{err:?}"
        );
    }

    #[expect(clippy::too_many_arguments)]
    async fn seed_parent_with_children(
        db: Arc<dyn Database>,
        pool: &sqlx::PgPool,
        parent: &str,
        child: &str,
        fk: &str,
        on_delete: Option<&str>,
        n_children: usize,
    ) -> Uuid {
        let resources = Resources::new(Arc::clone(&db));
        let fields = Fields::new(Arc::clone(&db));
        let bindings = ResourceFields::new(Arc::clone(&db));
        let manager = Manager::new(pool.clone());

        let parent_row = resources
            .create(CreateResource {
                name: parent.to_owned(),
                enabled: Some(true),
                ..Default::default()
            })
            .await
            .expect("parent resource");
        manager.ensure_table(parent).await.expect("parent table");

        let child_row = resources
            .create(CreateResource {
                name: child.to_owned(),
                enabled: Some(true),
                ..Default::default()
            })
            .await
            .expect("child resource");
        manager.ensure_table(child).await.expect("child table");

        let mut relations = json!({
            "resource": parent,
            "field": "id",
            "type": "many-to-one",
        });
        if let Some(policy) = on_delete {
            relations
                .as_object_mut()
                .expect("object")
                .insert("onDelete".to_owned(), json!(policy));
        }
        let fk_field = fields
            .create(CreateField {
                name: fk.to_owned(),
                field_type: "relation".to_owned(),
                relations: Some(relations),
                ..Default::default()
            })
            .await
            .expect("fk field");
        bindings
            .attach(AttachField {
                resource_id: child_row.id,
                field_id: fk_field.id,
                required: Some(true),
                ..Default::default()
            })
            .await
            .expect("bind fk");

        let parent_id = db.insert(parent, &json!({})).await.expect("parent row").id;
        for i in 0..n_children {
            db.insert(
                child,
                &json!({
                    fk: parent_id.to_string(),
                    "n": i,
                }),
            )
            .await
            .expect("child row");
        }
        drop(parent_row);
        parent_id
    }

    async fn count_live(db: &dyn Database, table: &str) -> i64 {
        db.count(table, None).await.expect("count")
    }

    async fn ensure_named_resource(db: Arc<dyn Database>, pool: &sqlx::PgPool, name: &str) {
        let resources = Resources::new(db);
        let manager = Manager::new(pool.clone());
        resources
            .create(CreateResource {
                name: name.to_owned(),
                enabled: Some(true),
                ..Default::default()
            })
            .await
            .unwrap_or_else(|_| panic!("create {name}"));
        manager
            .ensure_table(name)
            .await
            .unwrap_or_else(|_| panic!("table {name}"));
    }

    async fn bind_relation_fk(db: Arc<dyn Database>, child: &str, fk: &str, parent: &str, on_delete: Option<&str>) {
        bind_relation_fk_typed(db, child, fk, parent, "many-to-one", on_delete).await;
    }

    async fn bind_relation_fk_typed(
        db: Arc<dyn Database>,
        child: &str,
        fk: &str,
        parent: &str,
        cardinality: &str,
        on_delete: Option<&str>,
    ) {
        let fields = Fields::new(Arc::clone(&db));
        let bindings = ResourceFields::new(Arc::clone(&db));
        let resources = Resources::new(db);
        let mut relations = json!({
            "resource": parent,
            "field": "id",
            "type": cardinality,
        });
        if let Some(policy) = on_delete {
            relations
                .as_object_mut()
                .expect("object")
                .insert("onDelete".to_owned(), json!(policy));
        }
        let field = fields
            .create(CreateField {
                name: fk.to_owned(),
                field_type: "relation".to_owned(),
                relations: Some(relations),
                ..Default::default()
            })
            .await
            .expect("fk field");
        let child_row = resources.find(child).await.expect("find").expect("exists");
        bindings
            .attach(AttachField {
                resource_id: child_row.resource.id,
                field_id: field.id,
                required: Some(true),
                ..Default::default()
            })
            .await
            .expect("bind");
    }

    #[tokio::test]
    async fn fanout_overflow_errors_and_deletes_nothing() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        let parent_id = seed_parent_with_children(
            Arc::clone(&db),
            &pool,
            "fanout_parents",
            "fanout_children",
            "fanout_parent_id",
            None, // default cascade
            3,
        )
        .await;

        let err = soft_delete_with_on_delete_limited(db.as_ref(), "fanout_parents", parent_id, &[], 2)
            .await
            .expect_err("3 children with limit 2");
        assert_eq!(err, OnDeletePlanError::FanoutLimit { limit: 2 });

        assert_eq!(count_live(db.as_ref(), "fanout_parents").await, 1, "parent stays live");
        assert_eq!(
            count_live(db.as_ref(), "fanout_children").await,
            3,
            "children stay live after rollback"
        );
    }

    #[tokio::test]
    async fn cascade_inside_one_transaction_soft_deletes_all_children() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        let parent_id = seed_parent_with_children(
            Arc::clone(&db),
            &pool,
            "tx_parents",
            "tx_children",
            "tx_parent_id",
            None,
            2,
        )
        .await;

        let (deleted, victims) = soft_delete_with_on_delete_limited(db.as_ref(), "tx_parents", parent_id, &[], 10)
            .await
            .expect("cascade ok");
        assert!(deleted);
        assert_eq!(victims.len(), 2);
        assert_eq!(count_live(db.as_ref(), "tx_parents").await, 0);
        assert_eq!(count_live(db.as_ref(), "tx_children").await, 0);
    }

    #[tokio::test]
    async fn restrict_inside_transaction_leaves_parent_live() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        let parent_id = seed_parent_with_children(
            Arc::clone(&db),
            &pool,
            "restrict_parents",
            "restrict_children",
            "restrict_parent_id",
            Some("restrict"),
            1,
        )
        .await;

        let err = soft_delete_with_on_delete_limited(db.as_ref(), "restrict_parents", parent_id, &[], 10)
            .await
            .expect_err("restrict");
        assert!(
            matches!(
                err,
                OnDeletePlanError::Restricted {
                    child_resource: ref c,
                    ..
                } if c == "restrict_children"
            ),
            "{err:?}"
        );
        assert_eq!(count_live(db.as_ref(), "restrict_parents").await, 1);
        assert_eq!(count_live(db.as_ref(), "restrict_children").await, 1);
    }

    /// A ← B (cascade) ← C (cascade). Deleting A must soft-delete B and C.
    #[tokio::test]
    async fn two_level_cascade_soft_deletes_grandchildren() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        for name in ["chain_a", "chain_b", "chain_c"] {
            ensure_named_resource(Arc::clone(&db), &pool, name).await;
        }
        bind_relation_fk(Arc::clone(&db), "chain_b", "chain_a_id", "chain_a", None).await;
        bind_relation_fk(Arc::clone(&db), "chain_c", "chain_b_id", "chain_b", None).await;

        let a_id = db.insert("chain_a", &json!({})).await.expect("a").id;
        let b_id = db
            .insert("chain_b", &json!({ "chain_a_id": a_id.to_string() }))
            .await
            .expect("b")
            .id;
        db.insert("chain_c", &json!({ "chain_b_id": b_id.to_string() }))
            .await
            .expect("c");

        let (deleted, victims) = soft_delete_with_on_delete_limited(db.as_ref(), "chain_a", a_id, &[], 10)
            .await
            .expect("two-level cascade");
        assert!(deleted);
        assert_eq!(victims.len(), 2, "B and C both cascade: {victims:?}");
        let victim_resources: HashSet<&str> = victims.iter().map(|v| v.resource.as_str()).collect();
        assert!(victim_resources.contains("chain_b"));
        assert!(victim_resources.contains("chain_c"));
        assert_eq!(count_live(db.as_ref(), "chain_a").await, 0);
        assert_eq!(count_live(db.as_ref(), "chain_b").await, 0);
        assert_eq!(count_live(db.as_ref(), "chain_c").await, 0);
    }

    /// A ← B (cascade) ← C (restrict). Deleting A must refuse once B's restrict
    /// inbound is checked — nested restrict, not only root.
    #[tokio::test]
    async fn nested_restrict_on_cascade_victim_refuses_delete() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        for name in ["nest_a", "nest_b", "nest_c"] {
            ensure_named_resource(Arc::clone(&db), &pool, name).await;
        }
        bind_relation_fk(Arc::clone(&db), "nest_b", "nest_a_id", "nest_a", Some("cascade")).await;
        bind_relation_fk(Arc::clone(&db), "nest_c", "nest_b_id", "nest_b", Some("restrict")).await;

        let a_id = db.insert("nest_a", &json!({})).await.expect("a").id;
        let b_id = db
            .insert("nest_b", &json!({ "nest_a_id": a_id.to_string() }))
            .await
            .expect("b")
            .id;
        db.insert("nest_c", &json!({ "nest_b_id": b_id.to_string() }))
            .await
            .expect("c");

        let err = soft_delete_with_on_delete_limited(db.as_ref(), "nest_a", a_id, &[], 10)
            .await
            .expect_err("nested restrict");
        assert!(
            matches!(
                err,
                OnDeletePlanError::Restricted {
                    child_resource: ref c,
                    ..
                } if c == "nest_c"
            ),
            "{err:?}"
        );
        assert_eq!(count_live(db.as_ref(), "nest_a").await, 1);
        assert_eq!(count_live(db.as_ref(), "nest_b").await, 1);
        assert_eq!(count_live(db.as_ref(), "nest_c").await, 1);
    }

    /// Parent matches the caller's delete filters at load time, then a
    /// concurrent write moves it out of scope before the scoped lock/write.
    /// Soft-delete must refuse (same as scoped `db.delete`) and leave the row.
    #[tokio::test]
    async fn parent_leaving_scope_before_delete_refuses() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        ensure_named_resource(Arc::clone(&db), &pool, "scope_parents").await;
        ensure_named_resource(Arc::clone(&db), &pool, "scope_children").await;
        bind_relation_fk(
            Arc::clone(&db),
            "scope_children",
            "scope_parent_id",
            "scope_parents",
            None,
        )
        .await;

        let fields = Fields::new(Arc::clone(&db));
        let bindings = ResourceFields::new(Arc::clone(&db));
        let resources = Resources::new(Arc::clone(&db));
        let owner_field = fields
            .create(CreateField {
                name: "owner".to_owned(),
                field_type: "text".to_owned(),
                ..Default::default()
            })
            .await
            .expect("owner field");
        let parent_meta = resources.find("scope_parents").await.expect("find").expect("exists");
        bindings
            .attach(AttachField {
                resource_id: parent_meta.resource.id,
                field_id: owner_field.id,
                required: Some(true),
                ..Default::default()
            })
            .await
            .expect("bind owner");

        let parent_id = db
            .insert("scope_parents", &json!({ "owner": "alice" }))
            .await
            .expect("parent")
            .id;
        db.insert("scope_children", &json!({ "scope_parent_id": parent_id.to_string() }))
            .await
            .expect("child");

        // Simulate load_writable_row succeeding under alice's scope.
        let alice_scope = [DbFilter::data(
            "owner",
            FieldKind::Text,
            DbFilterOp::Eq,
            DbFilterValue::Text("alice".to_owned()),
        )];
        assert!(
            db.get("scope_parents", parent_id, &alice_scope)
                .await
                .expect("get")
                .is_some(),
            "parent is in alice's scope at load time"
        );

        // Concurrent update moves the parent out of the caller's delete filters
        // before the scoped lock/write (previous `db.delete(..., scope)` path).
        db.update("scope_parents", parent_id, &json!({ "owner": "bob" }), &[])
            .await
            .expect("transfer owner");

        let (deleted, victims) =
            soft_delete_with_on_delete_limited(db.as_ref(), "scope_parents", parent_id, &alice_scope, 10)
                .await
                .expect("scoped miss is Ok(false), not an error");
        assert!(!deleted, "lock-time scope must refuse the delete");
        assert!(victims.is_empty());
        assert_eq!(count_live(db.as_ref(), "scope_parents").await, 1);
        assert_eq!(
            count_live(db.as_ref(), "scope_children").await,
            1,
            "cascade must not commit when parent scope misses"
        );
    }

    /// Self-FK: a row that points at itself is soft-deleted during the cascade
    /// walk. That must still count as a successful parent delete (not 404).
    #[tokio::test]
    async fn self_referencing_fk_cycle_soft_deletes_parent() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        ensure_named_resource(Arc::clone(&db), &pool, "self_nodes").await;
        bind_relation_fk(Arc::clone(&db), "self_nodes", "self_parent_id", "self_nodes", None).await;

        let root_id = db.insert("self_nodes", &json!({})).await.expect("root").id;
        // Point at self so cascade soft-deletes the locked root mid-walk.
        db.update(
            "self_nodes",
            root_id,
            &json!({ "self_parent_id": root_id.to_string() }),
            &[],
        )
        .await
        .expect("self link");
        let child_id = db
            .insert("self_nodes", &json!({ "self_parent_id": root_id.to_string() }))
            .await
            .expect("child")
            .id;

        let (deleted, victims) = soft_delete_with_on_delete_limited(db.as_ref(), "self_nodes", root_id, &[], 10)
            .await
            .expect("self-FK cascade");
        assert!(deleted, "parent delete must succeed even if cascade hit it first");
        assert_eq!(count_live(db.as_ref(), "self_nodes").await, 0);
        // Child is a cascade victim; the root itself is not double-counted.
        assert!(
            victims.iter().any(|v| v.record.id == child_id),
            "child should be a cascade victim: {victims:?}"
        );
        assert!(
            victims.iter().all(|v| v.record.id != root_id),
            "root must not be listed as its own cascade victim: {victims:?}"
        );
    }

    /// Bidirectional one-to-one: L ↔ R. Deleting L cascade-deletes R, then
    /// walking R cascade-deletes L. Must commit successfully, not 404.
    #[tokio::test]
    async fn bidirectional_one_to_one_cycle_soft_deletes_both() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        ensure_named_resource(Arc::clone(&db), &pool, "pair_left").await;
        ensure_named_resource(Arc::clone(&db), &pool, "pair_right").await;
        bind_relation_fk_typed(
            Arc::clone(&db),
            "pair_left",
            "pair_right_id",
            "pair_right",
            "one-to-one",
            None,
        )
        .await;
        bind_relation_fk_typed(
            Arc::clone(&db),
            "pair_right",
            "pair_left_id",
            "pair_left",
            "one-to-one",
            None,
        )
        .await;

        let left_id = db.insert("pair_left", &json!({})).await.expect("left").id;
        let right_id = db
            .insert("pair_right", &json!({ "pair_left_id": left_id.to_string() }))
            .await
            .expect("right")
            .id;
        db.update(
            "pair_left",
            left_id,
            &json!({ "pair_right_id": right_id.to_string() }),
            &[],
        )
        .await
        .expect("link left→right");

        let (deleted, victims) = soft_delete_with_on_delete_limited(db.as_ref(), "pair_left", left_id, &[], 10)
            .await
            .expect("bidirectional O2O cascade");
        assert!(deleted);
        assert_eq!(count_live(db.as_ref(), "pair_left").await, 0);
        assert_eq!(count_live(db.as_ref(), "pair_right").await, 0);
        assert!(
            victims
                .iter()
                .any(|v| v.record.id == right_id && v.resource == "pair_right"),
            "right should be a cascade victim: {victims:?}"
        );
        assert!(
            victims.iter().all(|v| v.record.id != left_id),
            "left must not be listed as its own cascade victim: {victims:?}"
        );
    }

    /// Under READ COMMITTED, a cascade `UPDATE` that only predicates on
    /// `id IN (SELECT …)` can soft-delete a child whose FK was reparented after
    /// the subquery ran but before the row lock was acquired. Holding
    /// `FOR UPDATE` on the child forces that window; the outer `WHERE` must
    /// recheck `deleted_at` and the FK so the reparented row is skipped.
    #[tokio::test]
    async fn cascade_skips_child_reparented_between_discovery_and_update() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        ensure_named_resource(Arc::clone(&db), &pool, "reparent_parents").await;
        ensure_named_resource(Arc::clone(&db), &pool, "reparent_children").await;
        bind_relation_fk(
            Arc::clone(&db),
            "reparent_children",
            "reparent_parent_id",
            "reparent_parents",
            None,
        )
        .await;

        let parent_a = db.insert("reparent_parents", &json!({})).await.expect("a").id;
        let parent_b = db.insert("reparent_parents", &json!({})).await.expect("b").id;
        let child_id = db
            .insert(
                "reparent_children",
                &json!({ "reparent_parent_id": parent_a.to_string() }),
            )
            .await
            .expect("child")
            .id;

        // Hold the child row so the cascade UPDATE blocks after its subquery
        // captured the id, then reparent before releasing.
        let mut blocker = pool.begin().await.expect("blocker tx");
        sqlx::query(r#"SELECT id FROM "reparent_children" WHERE id = $1 FOR UPDATE"#)
            .bind(child_id)
            .fetch_one(&mut *blocker)
            .await
            .expect("lock child");

        let db_delete = Arc::clone(&db);
        let delete_task = tokio::spawn(async move {
            soft_delete_with_on_delete_limited(db_delete.as_ref(), "reparent_parents", parent_a, &[], 10).await
        });

        wait_for_ungranted_lock(&pool).await;

        sqlx::query(
            r#"UPDATE "reparent_children"
               SET data = jsonb_set(data, '{reparent_parent_id}', to_jsonb($1::text)),
                   updated_at = now()
               WHERE id = $2"#,
        )
        .bind(parent_b.to_string())
        .bind(child_id)
        .execute(&mut *blocker)
        .await
        .expect("reparent child");
        blocker.commit().await.expect("release child");

        let (deleted, victims) = delete_task.await.expect("join").expect("cascade ok");
        assert!(deleted, "parent A must still soft-delete");
        assert!(
            victims.iter().all(|v| v.record.id != child_id),
            "reparented child must not be a cascade victim: {victims:?}"
        );
        assert_eq!(count_live(db.as_ref(), "reparent_parents").await, 1, "only B remains");
        assert_eq!(
            count_live(db.as_ref(), "reparent_children").await,
            1,
            "child stays live"
        );
        let child = db
            .get("reparent_children", child_id, &[])
            .await
            .expect("get")
            .expect("live child");
        assert_eq!(
            child.data.get("reparent_parent_id"),
            Some(&json!(parent_b.to_string())),
            "child must still point at B"
        );
    }

    /// Membership / `refTable` atoms live on another table. Soft-delete must
    /// carry those predicates on the scoped parent `UPDATE` (and lock); if
    /// membership is revoked after load but before delete, refuse and leave
    /// dependents live.
    #[tokio::test]
    async fn membership_removed_before_delete_refuses_parent_write() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        ensure_named_resource(Arc::clone(&db), &pool, "mem_lists").await;
        ensure_named_resource(Arc::clone(&db), &pool, "mem_memberships").await;
        ensure_named_resource(Arc::clone(&db), &pool, "mem_items").await;
        bind_relation_fk(Arc::clone(&db), "mem_items", "mem_list_id", "mem_lists", None).await;

        let caller = Uuid::new_v4();
        let list_id = db
            .insert("mem_lists", &json!({ "name": "shared" }))
            .await
            .expect("list")
            .id;
        let membership_id = db
            .insert(
                "mem_memberships",
                &json!({
                    "list_id": list_id.to_string(),
                    "user_id": caller.to_string(),
                }),
            )
            .await
            .expect("membership")
            .id;
        db.insert("mem_items", &json!({ "mem_list_id": list_id.to_string() }))
            .await
            .expect("item");

        let member_scope = [DbFilter {
            field: "id".to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::In,
            value: DbFilterValue::Text(caller.to_string()),
            column: Some(DbColumn::Id),
            relation: None,
            ref_table: Some(DbRefTableSubquery {
                table: "mem_memberships".to_owned(),
                field: "list_id".to_owned(),
                claim_field: "user_id".to_owned(),
            }),
            or_group: None,
        }];
        assert!(
            db.get("mem_lists", list_id, &member_scope)
                .await
                .expect("get")
                .is_some(),
            "list is in caller's membership scope at load time"
        );

        sqlx::query(r#"UPDATE "mem_memberships" SET deleted_at = now() WHERE id = $1"#)
            .bind(membership_id)
            .execute(&pool)
            .await
            .expect("revoke membership");

        let (deleted, victims) =
            soft_delete_with_on_delete_limited(db.as_ref(), "mem_lists", list_id, &member_scope, 10)
                .await
                .expect("scope miss is Ok(false)");
        assert!(!deleted, "membership recheck must refuse the delete");
        assert!(victims.is_empty());
        assert_eq!(count_live(db.as_ref(), "mem_lists").await, 1, "list stays live");
        assert_eq!(
            count_live(db.as_ref(), "mem_items").await,
            1,
            "cascade must not run when parent scope misses"
        );
    }

    async fn attach_text_owner_field(db: Arc<dyn Database>, resource: &str) {
        let fields = Fields::new(Arc::clone(&db));
        let bindings = ResourceFields::new(Arc::clone(&db));
        let resources = Resources::new(db);
        let owner_field = fields
            .create(CreateField {
                name: "owner".to_owned(),
                field_type: "text".to_owned(),
                ..Default::default()
            })
            .await
            .expect("owner field");
        let meta = resources.find(resource).await.expect("find").expect("exists");
        bindings
            .attach(AttachField {
                resource_id: meta.resource.id,
                field_id: owner_field.id,
                required: Some(true),
                ..Default::default()
            })
            .await
            .expect("bind owner");
    }

    fn alice_owner_scope() -> [DbFilter; 1] {
        [DbFilter::data(
            "owner",
            FieldKind::Text,
            DbFilterOp::Eq,
            DbFilterValue::Text("alice".to_owned()),
        )]
    }

    /// Self-FK cycle must not let an unscoped bulk cascade soft-delete the root
    /// and skip the caller's scope. Leaving alice's filters before delete must
    /// refuse even when the row points at itself.
    #[tokio::test]
    async fn self_fk_scope_change_before_delete_refuses() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        ensure_named_resource(Arc::clone(&db), &pool, "self_scope_nodes").await;
        bind_relation_fk(
            Arc::clone(&db),
            "self_scope_nodes",
            "self_scope_parent_id",
            "self_scope_nodes",
            None,
        )
        .await;
        attach_text_owner_field(Arc::clone(&db), "self_scope_nodes").await;

        let root_id = db
            .insert("self_scope_nodes", &json!({ "owner": "alice" }))
            .await
            .expect("root")
            .id;
        // `update` replaces `data` wholesale — keep owner when adding the self-FK.
        db.update(
            "self_scope_nodes",
            root_id,
            &json!({
                "owner": "alice",
                "self_scope_parent_id": root_id.to_string(),
            }),
            &[],
        )
        .await
        .expect("self link");
        db.insert(
            "self_scope_nodes",
            &json!({
                "owner": "alice",
                "self_scope_parent_id": root_id.to_string(),
            }),
        )
        .await
        .expect("child");

        let alice_scope = alice_owner_scope();
        assert!(
            db.get("self_scope_nodes", root_id, &alice_scope)
                .await
                .expect("get")
                .is_some(),
            "root is in alice's scope at load time"
        );

        db.update("self_scope_nodes", root_id, &json!({ "owner": "bob" }), &[])
            .await
            .expect("transfer owner");

        let (deleted, victims) =
            soft_delete_with_on_delete_limited(db.as_ref(), "self_scope_nodes", root_id, &alice_scope, 10)
                .await
                .expect("scope miss is Ok(false)");
        assert!(!deleted, "scoped parent write must refuse before cascade");
        assert!(victims.is_empty());
        assert_eq!(
            count_live(db.as_ref(), "self_scope_nodes").await,
            2,
            "self-FK cycle must not soft-delete anything when scope misses"
        );
    }

    /// Bidirectional one-to-one: scoped soft-delete of L runs before cascade.
    /// Leaving the caller's filters before delete must refuse; R stays live.
    #[tokio::test]
    async fn bidirectional_o2o_scope_change_before_delete_refuses() {
        let Some(url) = crate::db::testing::configured_database_url() else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let pool = private.pool().clone();
        let charter_pool = crate::Pool::new(pool.clone());
        let db = database_for_pool(&charter_pool, otel::noop());

        ensure_named_resource(Arc::clone(&db), &pool, "pair_scope_left").await;
        ensure_named_resource(Arc::clone(&db), &pool, "pair_scope_right").await;
        bind_relation_fk_typed(
            Arc::clone(&db),
            "pair_scope_left",
            "pair_scope_right_id",
            "pair_scope_right",
            "one-to-one",
            None,
        )
        .await;
        bind_relation_fk_typed(
            Arc::clone(&db),
            "pair_scope_right",
            "pair_scope_left_id",
            "pair_scope_left",
            "one-to-one",
            None,
        )
        .await;
        attach_text_owner_field(Arc::clone(&db), "pair_scope_left").await;

        let left_id = db
            .insert("pair_scope_left", &json!({ "owner": "alice" }))
            .await
            .expect("left")
            .id;
        let right_id = db
            .insert(
                "pair_scope_right",
                &json!({ "pair_scope_left_id": left_id.to_string() }),
            )
            .await
            .expect("right")
            .id;
        // `update` replaces `data` wholesale — keep owner when linking.
        db.update(
            "pair_scope_left",
            left_id,
            &json!({
                "owner": "alice",
                "pair_scope_right_id": right_id.to_string(),
            }),
            &[],
        )
        .await
        .expect("link left→right");

        let alice_scope = alice_owner_scope();
        assert!(
            db.get("pair_scope_left", left_id, &alice_scope)
                .await
                .expect("get")
                .is_some(),
            "left is in alice's scope at load time"
        );

        db.update("pair_scope_left", left_id, &json!({ "owner": "bob" }), &[])
            .await
            .expect("transfer owner");

        let (deleted, victims) =
            soft_delete_with_on_delete_limited(db.as_ref(), "pair_scope_left", left_id, &alice_scope, 10)
                .await
                .expect("scope miss is Ok(false)");
        assert!(!deleted, "scoped parent write must refuse before cascade");
        assert!(victims.is_empty());
        assert_eq!(count_live(db.as_ref(), "pair_scope_left").await, 1);
        assert_eq!(
            count_live(db.as_ref(), "pair_scope_right").await,
            1,
            "O2O partner must stay live when left's scope misses"
        );
    }
}
