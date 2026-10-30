//! Include planner for JSON:API `?include=`. Walks the parsed [`IncludeTree`]
//! and turns each relation into a `LEFT JOIN` the resource read runs in the
//! same statement as the parent rows. Applies the same read-permission and
//! row-filter checks as the parent endpoint, including `claim`-based filters
//! resolved against the caller's [`Actor`](crate::v1::Actor).

use std::collections::{HashMap, HashSet};

use crate::db::{Cardinality, DbInclude, ReadRow, ResourceField, ResourceWithRelations};
use crate::validation::{ParamError, codes};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{ResourceService, filters, pick_permission, project_fields, to_resource_object};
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

/// One planned join plus the metadata [`assemble`] needs to build the response.
pub(super) struct PlannedInclude {
    pub(super) join: DbInclude,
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

/// Build `relationships` and the deduped `included` list from one read.
pub(super) fn assemble(rows: &[ReadRow], plan: &[PlannedInclude]) -> Sideload {
    let mut sideload = Sideload {
        by_parent: HashMap::new(),
        included: Vec::new(),
    };
    let mut seen: HashSet<(String, Uuid)> = HashSet::new();
    for row in rows {
        for (index, planned) in plan.iter().enumerate() {
            let matched = row.included.get(index).and_then(Option::as_ref);
            if planned.is_root {
                let linkage = matched.map_or_else(
                    || json!({ "data": null }),
                    |record| {
                        json!({
                            "data": {
                                "type": planned.target_type,
                                "id": record.id.to_string(),
                            }
                        })
                    },
                );
                sideload
                    .by_parent
                    .entry(row.record.id)
                    .or_default()
                    .insert(planned.relation_name.clone(), linkage);
            }
            if let Some(record) = matched
                && seen.insert((planned.target_type.clone(), record.id))
            {
                sideload.included.push(to_resource_object(
                    &planned.target_type,
                    record.clone(),
                    &planned.allowed_fields,
                ));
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
    let fk_field = field.name.clone();
    // The target's own row scope is pushed into the join: a sideload must not
    // widen what the role can read. `MatchNone` still emits a null linkage.
    let (blocked, scope_filters) =
        match filters::filters_to_db(perm.filters.as_ref(), walk.actor, &target.fields) {
            filters::DbFilterOutcome::AllowAll => (false, Vec::new()),
            filters::DbFilterOutcome::MatchNone => (true, Vec::new()),
            filters::DbFilterOutcome::Filters(filters) => (false, filters),
        };
    let fields: Vec<String> = allowed.iter().map(|field| field.name.clone()).collect();
    let target_owned = target_type.to_owned();
    let alias_index = *walk.aliases;
    *walk.aliases += 1;
    let alias = format!("i{alias_index}");
    walk.planned.push(PlannedInclude {
        join: DbInclude {
            alias: alias.clone(),
            table: target_owned.clone(),
            parent: frame.parent_alias.clone(),
            fk_field,
            filters: scope_filters,
            blocked,
            fields,
        },
        target_type: target_owned.clone(),
        relation_name: relation_name.to_owned(),
        allowed_fields: allowed.clone(),
        is_root: frame.is_root,
    });

    if subtree.is_empty() {
        return Ok(None);
    }
    Ok(Some(Frame {
        type_name: target_owned,
        allowed_fields: allowed,
        parent_alias: alias,
        subtree: subtree.clone(),
        is_root: false,
    }))
}

#[cfg(test)]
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
    use chrono::Utc;
    use serde_json::{Value, json};
    use uuid::Uuid;

    use crate::db::{DbInclude, ReadRow, Record, ResourceField};

    use super::{PlannedInclude, assemble, extract_fk};

    // Row-filter matching is covered by `super::filters`. These tests cover
    // foreign-key parsing and turning joined rows into a JSON:API sideload.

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

    fn planned(relation: &str, target: &str, is_root: bool) -> PlannedInclude {
        PlannedInclude {
            join: DbInclude {
                alias: "i0".to_owned(),
                table: target.to_owned(),
                parent: DbInclude::ROOT_PARENT.to_owned(),
                fk_field: relation.to_owned(),
                filters: Vec::new(),
                blocked: false,
                fields: vec!["name".to_owned()],
            },
            target_type: target.to_owned(),
            relation_name: relation.to_owned(),
            allowed_fields: vec![attribute("name")],
            is_root,
        }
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
                included: vec![Some(user_row.clone()), Some(team_row.clone())],
            },
            ReadRow {
                record: record(parent_b, json!({})),
                included: vec![Some(user_row), Some(team_row)],
            },
            ReadRow {
                record: record(parent_c, json!({})),
                included: vec![None, None],
            },
        ];
        let plan = vec![
            planned("author_id", "users", true),
            planned("team_id", "teams", false),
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
}
