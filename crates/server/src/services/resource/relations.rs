//! Existence checks for `relation`-typed fields: the UUID must name a live
//! row on the declared target resource.

use std::collections::{HashMap, HashSet};

use kernel::db::{Database, ResourceField};
use kernel::validation::{ValidationErrors, Validator};
use serde_json::{Map, Value};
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
        let Some(s) = raw.as_str() else {
            continue;
        };
        let Ok(id) = Uuid::parse_str(s) else {
            continue;
        };
        by_target
            .entry(rel.resource.clone())
            .or_default()
            .push((field.name.clone(), id));
    }

    for (target, refs) in by_target {
        let ids: Vec<Uuid> = refs.iter().map(|(_, id)| *id).collect();
        let unique: Vec<Uuid> = ids
            .iter()
            .copied()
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
                for (name, _) in refs {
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
