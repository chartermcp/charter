//! Include planner for JSON:API `?include=`. Walks the parsed [`IncludeTree`]
//! and turns each relation into a join or a post-fetch to-many load.

use std::collections::{HashMap, HashSet};

use crate::db::{Cardinality, DbFilter, DbInclude, ReadRow, ResourceField, ResourceWithRelations};
use kernel::validation::{ParamError, codes};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{ResourceService, filters, pick_permission, project_fields, relations, to_resource_object};
use crate::v1::actor::Actor;
use crate::v1::context::{Action, ResourceContext};
use crate::v1::include_query::IncludeTree;

/// Output of [`assemble`]: `by_parent` carries one linkage entry per parent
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

/// One planned include plus the metadata [`assemble`] needs to build the response.
pub(super) struct PlannedInclude {
    /// Present for to-one (forward FK) joins folded into the parent SQL read.
    pub(super) join: Option<DbInclude>,
    pub(super) cardinality: Cardinality,
    /// Resource that owns the relation field (root or intermediate).
    pub(super) source_resource: String,
    /// When set, to-many loads use ids from this earlier include slot.
    pub(super) parent_include_index: Option<usize>,
    /// Row-scope filters for the target (also stored on `join` for to-one).
    pub(super) scope_filters: Vec<DbFilter>,
    /// Scope matches nothing; to-many loads return empty.
    pub(super) blocked: bool,
    /// Source field used for to-many post-fetch.
    pub(super) source_field: ResourceField,
    pub(super) target_type: String,
    pub(super) relation_name: String,
    pub(super) allowed_fields: Vec<ResourceField>,
    /// Root relations emit `relationships` on the parent resource.
    pub(super) is_root: bool,
}

/// Walk `include` and check every relation the caller asked for. Does not read
/// resource rows; the caller folds [`PlannedInclude::join`] into one statement.
pub(super) async fn plan(
    service: &ResourceService,
    parent_ctx: &ResourceContext,
    actor: Option<&Actor>,
    include: &IncludeTree,
    role: &str,
) -> Result<Vec<PlannedInclude>, SideloadError> {
    if include.is_empty() {
        return Ok(Vec::new());
    }

    let mut planned = Vec::new();
    let mut errors: Vec<ParamError> = Vec::new();
    {
        let mut cache: HashMap<String, ResourceWithRelations> = HashMap::new();
        let mut aliases = 0_usize;
        let mut walk = WalkState {
            cache: &mut cache,
            planned: &mut planned,
            aliases: &mut aliases,
            role,
            actor,
        };

        let mut stack = vec![Frame {
            type_name: parent_ctx.resource.name.clone(),
            allowed_fields: parent_ctx.allowed_fields.clone(),
            parent_alias: DbInclude::ROOT_PARENT.to_owned(),
            subtree: include.clone(),
            is_root: true,
            parent_include_index: None,
        }];
        while let Some(frame) = stack.pop() {
            let mut children = Vec::new();
            for (relation_name, subtree) in frame.subtree.iter() {
                match plan_relation(service, &frame, relation_name, subtree, &mut walk).await {
                    Ok(Some(child)) => children.push(child),
                    Ok(None) => {}
                    Err(StepError::Bad(error)) => errors.push(error),
                    Err(StepError::Fatal(msg)) => return Err(SideloadError::Internal(msg)),
                }
            }
            for child in children.into_iter().rev() {
                stack.push(child);
            }
        }
    }
    if !errors.is_empty() {
        return Err(SideloadError::BadRequest(errors));
    }
    Ok(planned)
}

/// SQL joins for to-one includes, in the same order as [`PlannedInclude`] entries
/// that have a join.
#[must_use]
pub(super) fn join_list(plan: &[PlannedInclude]) -> Vec<DbInclude> {
    plan.iter().filter_map(|item| item.join.clone()).collect()
}

/// After the parent SQL read, expand join slots to plan order and load to-many.
pub(super) async fn materialize_includes(
    service: &ResourceService,
    source_resource: &str,
    rows: &mut [ReadRow],
    plan: &[PlannedInclude],
) -> Result<(), SideloadError> {
    // Map SQL join results (only to-one) onto full plan-sized slots.
    for row in rows.iter_mut() {
        let joins = std::mem::take(&mut row.included);
        let mut join_iter = joins.into_iter();
        let mut slots = Vec::with_capacity(plan.len());
        for planned in plan {
            if planned.join.is_some() {
                slots.push(join_iter.next().unwrap_or_default());
            } else {
                slots.push(Vec::new());
            }
        }
        row.included = slots;
    }

    for (index, planned) in plan.iter().enumerate() {
        if !planned.cardinality.is_to_many() {
            continue;
        }
        let fields: Vec<String> = planned.allowed_fields.iter().map(|f| f.name.clone()).collect();
        // Collect parent ids from the correct resource (root or nested to-one).
        let mut parent_ids: Vec<Uuid> = Vec::new();
        for row in rows.iter() {
            match planned.parent_include_index {
                Some(nested_include) => {
                    for record in row.included.get(nested_include).into_iter().flatten() {
                        parent_ids.push(record.id);
                    }
                }
                None => parent_ids.push(row.record.id),
            }
        }
        parent_ids.sort_unstable();
        parent_ids.dedup();
        let loaded = relations::load_to_many_records(
            service.db.as_ref(),
            &service.resources,
            &planned.source_resource,
            &parent_ids,
            &planned.source_field,
            &fields,
            &planned.scope_filters,
            planned.blocked,
        )
        .await
        .map_err(SideloadError::Internal)?;
        for row in rows.iter_mut() {
            let mut related = Vec::new();
            match planned.parent_include_index {
                Some(nested_include) => {
                    for record in row.included.get(nested_include).into_iter().flatten() {
                        if let Some(children) = loaded.get(&record.id) {
                            related.extend(children.iter().cloned());
                        }
                    }
                }
                None => {
                    related = loaded.get(&row.record.id).cloned().unwrap_or_default();
                }
            }
            row.included[index] = related;
        }
    }
    let _ = source_resource;
    Ok(())
}

/// Build `relationships` and the deduped `included` list from one read.
pub(super) fn assemble(rows: &[ReadRow], plan: &[PlannedInclude]) -> Sideload {
    let mut sideload = Sideload {
        by_parent: HashMap::new(),
        included: Vec::new(),
    };
    let mut seen: HashSet<(String, Uuid)> = HashSet::new();
    for row in rows {
        for (index, planned) in plan.iter().enumerate() {
            let matched = row.included.get(index).cloned().unwrap_or_default();
            if planned.is_root {
                let linkage = if planned.cardinality.is_to_many() {
                    let data: Vec<Value> = matched
                        .iter()
                        .map(|record| {
                            json!({
                                "type": planned.target_type,
                                "id": record.id.to_string(),
                            })
                        })
                        .collect();
                    json!({ "data": data })
                } else {
                    matched.first().map_or_else(
                        || json!({ "data": null }),
                        |record| {
                            json!({
                                "data": {
                                    "type": planned.target_type,
                                    "id": record.id.to_string(),
                                }
                            })
                        },
                    )
                };
                sideload
                    .by_parent
                    .entry(row.record.id)
                    .or_default()
                    .insert(planned.relation_name.clone(), linkage);
            }
            for record in matched {
                if seen.insert((planned.target_type.clone(), record.id)) {
                    sideload.included.push(to_resource_object(
                        &planned.target_type,
                        record,
                        &planned.allowed_fields,
                    ));
                }
            }
        }
    }
    sideload
}

struct Frame {
    type_name: String,
    allowed_fields: Vec<ResourceField>,
    parent_alias: String,
    subtree: IncludeTree,
    /// Root relations emit `relationships`. Nested ones only fill `included`.
    is_root: bool,
    /// Plan index of the to-one include that produced this frame's rows.
    parent_include_index: Option<usize>,
}

enum StepError {
    Bad(ParamError),
    Fatal(String),
}

/// Metadata cache and the joins accumulated so far. Bundled so the step stays
/// under the clippy argument limit.
struct WalkState<'a> {
    cache: &'a mut HashMap<String, ResourceWithRelations>,
    planned: &'a mut Vec<PlannedInclude>,
    aliases: &'a mut usize,
    role: &'a str,
    actor: Option<&'a Actor>,
}

async fn plan_relation(
    service: &ResourceService,
    frame: &Frame,
    relation_name: &str,
    subtree: &IncludeTree,
    walk: &mut WalkState<'_>,
) -> Result<Option<Frame>, StepError> {
    let field = frame
        .allowed_fields
        .iter()
        .find(|f| f.name == relation_name || f.relation().and_then(|rel| rel.name).as_deref() == Some(relation_name))
        .ok_or_else(|| {
            StepError::Bad(bad(format!(
                "include {relation_name:?} is not a readable relation of {:?}",
                frame.type_name
            )))
        })?
        .clone();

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

    match &rel.cardinality {
        Cardinality::ManyToOne | Cardinality::OneToOne | Cardinality::OneToMany | Cardinality::ManyToMany => {}
        Cardinality::Unknown(other) => {
            return Err(StepError::Bad(bad(format!(
                "relation {relation_name:?} of {:?} has unsupported cardinality `{other}`",
                frame.type_name
            ))));
        }
    }

    let target_type = rel.resource.as_str();

    if !walk.cache.contains_key(target_type) {
        let loaded = service
            .resources
            .find(target_type)
            .await
            .map_err(|e| StepError::Fatal(format!("load target {target_type:?}: {e}")))?
            .ok_or_else(|| StepError::Bad(bad(format!("include target resource {target_type:?} does not exist"))))?;
        walk.cache.insert(target_type.to_owned(), loaded);
    }
    let target = &walk.cache[target_type];

    let role = walk.role;
    let (allowed, blocked, scope_filters) = if let Some(perm) = pick_permission(&target.permissions, role, Action::Read)
    {
        let allowed = project_fields(&target.fields, &perm.fields);
        let (blocked, scope_filters) = match filters::filters_to_db(perm.filters.as_ref(), walk.actor, &target.fields) {
            filters::DbFilterOutcome::AllowAll => (false, Vec::new()),
            filters::DbFilterOutcome::MatchNone => (true, Vec::new()),
            filters::DbFilterOutcome::Filters(filters) => (false, filters),
        };
        (allowed, blocked, scope_filters)
    } else if let Some(actor) = walk.actor
        && let Some(ctx) = crate::v1::auth_users_self_read_context(target, actor.user_id, role)
    {
        // Same self-row rule as GET /v1/auth_users/{id}: include the caller's
        // own account with default attributes; other accounts stay out of scope.
        let scope_filters = match ctx.row_scope {
            crate::v1::RowScope::Filters(filters) => filters,
            crate::v1::RowScope::AllowAll => Vec::new(),
            crate::v1::RowScope::MatchNone => {
                return Err(StepError::Bad(bad(format!(
                    "role {role:?} may not read {target_type:?} \
                     — cannot include {relation_name:?}"
                ))));
            }
        };
        (ctx.allowed_fields, false, scope_filters)
    } else {
        return Err(StepError::Bad(bad(format!(
            "role {role:?} may not read {target_type:?} \
             — cannot include {relation_name:?}"
        ))));
    };
    let fields: Vec<String> = allowed.iter().map(|field| field.name.clone()).collect();
    let target_owned = target_type.to_owned();
    let alias_index = *walk.aliases;
    *walk.aliases += 1;
    let alias = format!("i{alias_index}");

    let join = rel.cardinality.stores_local_fk().then(|| DbInclude {
        alias: alias.clone(),
        table: target_owned.clone(),
        parent: frame.parent_alias.clone(),
        fk_field: field.name.clone(),
        filters: scope_filters.clone(),
        blocked,
        fields,
    });

    let plan_index = walk.planned.len();
    let public_name = relationship_key(field.name.as_str(), rel.name.as_deref());
    walk.planned.push(PlannedInclude {
        join,
        cardinality: rel.cardinality.clone(),
        source_resource: frame.type_name.clone(),
        parent_include_index: frame.parent_include_index,
        scope_filters,
        blocked,
        source_field: field,
        target_type: target_owned.clone(),
        relation_name: public_name,
        allowed_fields: allowed.clone(),
        is_root: frame.is_root,
    });

    // Nested includes under to-many are not supported in this pass.
    if rel.cardinality.is_to_many() {
        if !subtree.is_empty() {
            return Err(StepError::Bad(bad(format!(
                "nested include under to-many relation {relation_name:?} is not supported"
            ))));
        }
        return Ok(None);
    }

    if subtree.is_empty() {
        return Ok(None);
    }
    Ok(Some(Frame {
        type_name: target_owned,
        allowed_fields: allowed,
        parent_alias: alias,
        subtree: subtree.clone(),
        is_root: false,
        parent_include_index: Some(plan_index),
    }))
}

/// JSON:API relationship name for a root include.
///
/// `?include=` accepts the field name or the alias. The response key is the
/// alias when one is set, so it matches the docs and the include the client sent.
fn relationship_key(field_name: &str, alias: Option<&str>) -> String {
    match alias {
        Some(name) if !name.is_empty() => name.to_owned(),
        Some(_) | None => field_name.to_owned(),
    }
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
    use chrono::Utc;
    use serde_json::{Value, json};
    use uuid::Uuid;

    use crate::db::{Cardinality, DbInclude, ReadRow, Record, ResourceField};

    use super::{PlannedInclude, assemble, relationship_key};

    fn attribute(name: &str) -> ResourceField {
        let now = Utc::now();
        ResourceField {
            id: Uuid::nil(),
            field_id: Uuid::nil(),
            resource_id: Uuid::nil(),
            name: name.to_owned(),
            field_type: "string".to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            is_unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn record(id: Uuid, data: Value) -> Record {
        let now = Utc::now();
        Record {
            id,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            data,
        }
    }

    fn planned(relation: &str, target: &str, is_root: bool, to_many: bool) -> PlannedInclude {
        let cardinality = if to_many {
            Cardinality::OneToMany
        } else {
            Cardinality::ManyToOne
        };
        PlannedInclude {
            join: Some(DbInclude {
                alias: "i0".to_owned(),
                table: target.to_owned(),
                parent: DbInclude::ROOT_PARENT.to_owned(),
                fk_field: relation.to_owned(),
                filters: Vec::new(),
                blocked: false,
                fields: vec!["name".to_owned()],
            }),
            cardinality,
            source_resource: "posts".to_owned(),
            parent_include_index: None,
            scope_filters: Vec::new(),
            blocked: false,
            source_field: attribute(relation),
            target_type: target.to_owned(),
            relation_name: relation.to_owned(),
            allowed_fields: vec![attribute("name")],
            is_root,
        }
    }

    #[test]
    fn relationship_key_uses_the_alias_when_one_is_set() {
        assert_eq!(relationship_key("kiln_id", Some("kiln")), "kiln");
        assert_eq!(relationship_key("glaze_ids", Some("glazes")), "glazes");
        assert_eq!(relationship_key("kiln_id", None), "kiln_id");
        assert_eq!(relationship_key("kiln_id", Some("")), "kiln_id");
    }

    #[test]
    fn assemble_links_the_root_dedups_included_and_nulls_a_miss() {
        let parent_a = Uuid::new_v4();
        let parent_b = Uuid::new_v4();
        let parent_c = Uuid::new_v4();
        let user = Uuid::new_v4();
        let team = Uuid::new_v4();
        let user_row = record(user, json!({"name": "Ada", "hidden": "x"}));
        let team_row = record(team, json!({"name": "Core"}));
        let rows = vec![
            ReadRow {
                record: record(parent_a, json!({})),
                included: vec![vec![user_row.clone()], vec![team_row.clone()]],
            },
            ReadRow {
                record: record(parent_b, json!({})),
                included: vec![vec![user_row], vec![team_row]],
            },
            ReadRow {
                record: record(parent_c, json!({})),
                included: vec![vec![], vec![]],
            },
        ];
        let plan = vec![
            planned("author_id", "users", true, false),
            planned("team_id", "teams", false, false),
        ];

        let sideload = assemble(&rows, &plan);

        let link = &sideload.by_parent[&parent_a]["author_id"];
        assert_eq!(link["data"]["type"], "users");
        assert_eq!(link["data"]["id"], user.to_string());
        assert!(sideload.by_parent[&parent_a].get("team_id").is_none());
        assert!(sideload.by_parent[&parent_c]["author_id"]["data"].is_null());

        assert_eq!(sideload.included.len(), 2);
        assert_eq!(sideload.included[0]["id"], user.to_string());
        assert_eq!(sideload.included[0]["attributes"]["name"], "Ada");
        assert!(
            sideload.included[0]["attributes"].get("hidden").is_none(),
            "projection drops keys the role cannot read"
        );
        assert_eq!(sideload.included[1]["type"], "teams");
    }

    #[test]
    fn assemble_emits_to_many_linkage_arrays() {
        let parent = Uuid::new_v4();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let rows = vec![ReadRow {
            record: record(parent, json!({})),
            included: vec![vec![
                record(a, json!({"name": "one"})),
                record(b, json!({"name": "two"})),
            ]],
        }];
        let plan = vec![planned("posts", "posts", true, true)];
        let sideload = assemble(&rows, &plan);
        let data = &sideload.by_parent[&parent]["posts"]["data"];
        assert!(data.is_array());
        assert_eq!(data.as_array().unwrap().len(), 2);
    }
}
