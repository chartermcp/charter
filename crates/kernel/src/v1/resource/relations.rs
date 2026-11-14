//! Existence checks and set-sync for `relation`-typed fields.

use std::collections::{HashMap, HashSet};

use crate::db::{
    Cardinality, Database, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, FieldKind, Record,
    ResourceField, Resources, junction_fk_keys, junction_source_key, junction_table_name,
    junction_target_key, self_edge_ordered_ids,
};
use crate::registry::authz::pick_permission;
use crate::registry::relation_provision::resolve_inverse_fk_name;
use crate::validation::{ValidationErrors, Validator};
use serde_json::{Map, Value, json};
use uuid::Uuid;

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
                if let Err(msg) = sync_one_to_many(
                    db,
                    resources,
                    source_resource,
                    source_id,
                    &rel.resource,
                    &ids,
                    actor,
                )
                .await
                {
                    v.push(&field.name, "invalid_relation", msg);
                }
            }
            Cardinality::ManyToMany => {
                if let Err(msg) = sync_many_to_many(
                    db,
                    resources,
                    source_resource,
                    source_id,
                    &rel.resource,
                    &ids,
                    actor,
                )
                .await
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
    let child_ctx =
        crate::v1::authorize_for_actor(&child_loaded, actor, crate::v1::context::Action::Update)
            .map_err(|e| match e {
                crate::v1::AuthorizeError::NoPermission { role } => format!(
                    "role `{role}` may not update `{child_resource}` — cannot sync one-to-many"
                ),
                crate::v1::AuthorizeError::NoRole => {
                    "an authenticated role is required to sync one-to-many".to_owned()
                }
                crate::v1::AuthorizeError::ReadOnly => {
                    format!("`{child_resource}` is read-only — cannot sync one-to-many")
                }
                crate::v1::AuthorizeError::NotFound => {
                    format!("child resource `{child_resource}` is not available")
                }
            })?;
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
        let existing_fk = child
            .data
            .get(&fk)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if let Some(owner) = existing_fk
            && owner != parent_id.to_string()
        {
            return Err(format!(
                "related `{child_resource}` row `{id}` already belongs to another parent"
            ));
        }
        let mut data = match child.data {
            Value::Object(map) => map,
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => Map::new(),
        };
        data.insert(fk.clone(), Value::String(parent_id.to_string()));
        to_attach.push((*id, data));
    }

    for child in &unlinkable {
        if !desired_set.contains(&child.id) {
            let mut data = match &child.data {
                Value::Object(map) => map.clone(),
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Array(_) => Map::new(),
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
    let (read_blocked, read_scope) =
        related_read_scope(resources, target_resource, role, Some(actor)).await?;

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
    }];
    filters.extend(scope.iter().cloned());
    list_all_matching(db, table, filters).await
}

async fn list_all_matching(
    db: &dyn Database,
    table: &str,
    filters: Vec<DbFilter>,
) -> Result<Vec<Record>, String> {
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
        let n = page.len();
        all.extend(page);
        if n < 1_000 {
            break;
        }
        offset += PAGE;
    }
    Ok(all)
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
    let table = junction_table_name(source_resource, target_resource);
    if source_resource == target_resource {
        let (a_key, b_key) = junction_fk_keys(source_resource, target_resource);
        let as_a = list_children_by_fk(db, &table, &a_key, source_id, &[]).await?;
        let as_b = list_children_by_fk(db, &table, &b_key, source_id, &[]).await?;
        let mut out = Vec::with_capacity(as_a.len() + as_b.len());
        let mut seen_edges = HashSet::new();
        for edge in as_a {
            if !seen_edges.insert(edge.id) {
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
            out.push(JunctionNeighbor {
                edge,
                other_id: other,
            });
        }
        for edge in as_b {
            if !seen_edges.insert(edge.id) {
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
            out.push(JunctionNeighbor {
                edge,
                other_id: other,
            });
        }
        return Ok(out);
    }

    let source_key = junction_source_key(source_resource, target_resource);
    let target_key = junction_target_key(source_resource, target_resource);
    let edges = list_children_by_fk(db, &table, &source_key, source_id, &[]).await?;
    Ok(edges
        .into_iter()
        .filter_map(|edge| {
            let other_id = edge
                .data
                .get(&target_key)
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())?;
            Some(JunctionNeighbor { edge, other_id })
        })
        .collect())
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
            let neighbors =
                list_junction_neighbors(db, source_resource, &rel.resource, source_id).await?;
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
            for source_id in source_ids {
                let mut filters = vec![DbFilter {
                    field: fk.clone(),
                    op: DbFilterOp::Eq,
                    value: DbFilterValue::Text(source_id.to_string()),
                    kind: FieldKind::Text,
                }];
                filters.extend(scope.iter().cloned());
                let mut rows = list_all_matching(db, &rel.resource, filters).await?;
                project_records(&mut rows, target_fields);
                out.insert(*source_id, rows);
            }
        }
        Cardinality::ManyToMany => {
            for source_id in source_ids {
                let neighbors =
                    list_junction_neighbors(db, source_resource, &rel.resource, *source_id).await?;
                let target_ids: Vec<Uuid> = neighbors.into_iter().map(|n| n.other_id).collect();
                let mut rows = if target_ids.is_empty() {
                    Vec::new()
                } else {
                    db.list_by_ids(&rel.resource, &target_ids, scope)
                        .await
                        .map_err(|e| e.to_string())?
                };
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
    let Some(perm) = pick_permission(&loaded.permissions, role, crate::v1::context::Action::Read)
    else {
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
