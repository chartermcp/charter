//! Read-path helpers shared between the GET handlers in `get.rs`, the
//! request middleware in `middleware.rs`, and the include resolver in
//! `sideload.rs`.
//!
//! Each function used to be private to its original module; lifting them
//! here lets the sideloader reuse the exact same projection + permission
//! lookup logic that the parent endpoint runs, so an included resource
//! sees the world the same way a direct `/v1/{type}` request would.

use db::{FieldRow, PermissionRow, Record};
use serde_json::{Map, Value, json};

use crate::context::Action;

/// Build a JSON:API resource object `{ type, id, attributes }` from a
/// record row, projecting `record.data` to the rows in `attribute_fields`.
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

/// Find the `(role, action)` permission row for the caller, or `None` if
/// the role has no permission for that action on the resource.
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
/// permission's `fields` jsonb array. A permission `fields` value that
/// isn't a JSON array (or is empty) yields an empty allowed set — "no
/// fields visible" — never "all fields visible."
pub(crate) fn project_fields(fields: &[FieldRow], permission_fields: &Value) -> Vec<FieldRow> {
    let Some(allowed) = permission_fields.as_array() else {
        return Vec::new();
    };
    let allowed_names: std::collections::HashSet<&str> =
        allowed.iter().filter_map(|v| v.as_str()).collect();
    fields
        .iter()
        .filter(|f| allowed_names.contains(f.name.as_str()))
        .cloned()
        .collect()
}
