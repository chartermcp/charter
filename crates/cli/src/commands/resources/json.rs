//! `--json` output shapes for `charter resources` and the writer that prints
//! them. `database::db::ResourceRow`, `database::db::ResourceField`, and `database::db::PermissionRow`
//! already derive `Serialize`; the wrappers here exist only where the shape
//! on the wire differs from what the database types provide directly.

use serde::Serialize;

/// `--json` shape for `resources view`.
#[derive(Serialize)]
pub(super) struct ResourceView<'a> {
    pub resource: &'a database::db::ResourceRow,
    pub fields: &'a [database::db::ResourceField],
    pub permissions: &'a [database::db::PermissionRow],
}

/// `--json` shape for `resources attach`; `index` is the per-field jsonb
/// index the binding provisioned, or `null` if it didn't need one.
#[derive(Serialize)]
pub(super) struct BindingAttached<'a> {
    #[serde(flatten)]
    pub binding: &'a database::db::ResourceField,
    pub index: Option<&'a str>,
}

/// `--json` shape for `resources update-field`; same shape as attach.
#[derive(Serialize)]
pub(super) struct BindingUpdated<'a> {
    #[serde(flatten)]
    pub binding: &'a database::db::ResourceField,
    pub index: Option<&'a str>,
}

/// `--json` shape for `resources detach`.
#[derive(Serialize)]
pub(super) struct BindingDetached<'a> {
    pub field_id: uuid::Uuid,
    pub name: &'a str,
    pub resource: &'a str,
    pub index_dropped: bool,
}

/// `--json` shape for `resources create`; `table` is the actual (possibly
/// truncated) table name `ensure_table` used.
#[derive(Serialize)]
pub(super) struct ResourceCreated<'a> {
    #[serde(flatten)]
    pub resource: &'a database::db::ResourceRow,
    // `database::db::safe_table_name` can lowercase, substitute characters, or
    // truncate-with-hash, so the caller can't reliably re-derive the
    // physical table name from the resource name.
    pub table: &'a str,
}

/// `--json` shape for `resources delete`.
#[derive(Serialize)]
pub(super) struct ResourceDeleted<'a> {
    pub id: uuid::Uuid,
    pub name: &'a str,
    pub purged: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // Built via `from_value` rather than a struct literal with a `chrono`
    // value: this crate has no direct `chrono` dependency (only `db` does),
    // and `ResourceRow`/`FieldRow`/`PermissionRow` already derive
    // `Deserialize`, so a JSON fixture round-trips through the real types.
    const TIMESTAMP: &str = "2026-08-12T03:04:05Z";
    const NIL_ID: &str = "00000000-0000-0000-0000-000000000000";

    fn sample_resource() -> database::db::ResourceRow {
        serde_json::from_value(json!({
            "id": NIL_ID,
            "name": "posts",
            "description": null,
            "enabled": true,
            "read_only": false,
            "allow_anonymous_access": false,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
        }))
        .unwrap()
    }

    fn sample_field() -> database::db::ResourceField {
        serde_json::from_value(json!({
            "id": NIL_ID,
            "field_id": NIL_ID,
            "resource_id": NIL_ID,
            "name": "title",
            "field_type": "string",
            "required": true,
            "sortable": false,
            "searchable": true,
            "is_unique": false,
            "display_name": null,
            "description": null,
            "content_type": null,
            "default_value": null,
            "enum_values": null,
            "validations": null,
            "generated_from": null,
            "relations": null,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
        }))
        .unwrap()
    }

    fn sample_permission() -> database::db::PermissionRow {
        serde_json::from_value(json!({
            "id": NIL_ID,
            "resource_id": NIL_ID,
            "role": "admin",
            "action": "read",
            "fields": ["*"],
            "filters": null,
            "checks": null,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
        }))
        .unwrap()
    }

    #[test]
    fn resource_created_serializes_flat_with_no_resource_key() {
        let resource = sample_resource();
        let created = ResourceCreated {
            resource: &resource,
            table: "posts",
        };

        let value = serde_json::to_value(&created).unwrap();
        let object = value.as_object().unwrap();

        assert!(
            object.get("resource").is_none(),
            "expected a flat object, found a nested \"resource\" key: {value}"
        );
        assert_eq!(object["name"], json!("posts"));
        assert_eq!(object["table"], json!("posts"));
        assert_eq!(object["id"], json!(uuid::Uuid::nil()));
    }

    #[test]
    fn resource_view_nests_under_resource_fields_and_permissions() {
        let resource = sample_resource();
        let view = ResourceView {
            resource: &resource,
            fields: &[],
            permissions: &[],
        };

        let value = serde_json::to_value(&view).unwrap();

        assert_eq!(value["resource"]["name"], json!("posts"));
        assert_eq!(value["fields"], json!([]));
        assert_eq!(value["permissions"], json!([]));
    }

    #[test]
    fn resource_view_carries_non_empty_fields_and_permissions() {
        let resource = sample_resource();
        let fields = [sample_field()];
        let permissions = [sample_permission()];
        let view = ResourceView {
            resource: &resource,
            fields: &fields,
            permissions: &permissions,
        };

        let value = serde_json::to_value(&view).unwrap();

        assert_eq!(value["fields"][0]["name"], json!("title"));
        assert_eq!(value["permissions"][0]["role"], json!("admin"));
    }

    #[test]
    fn resource_deleted_has_exactly_id_name_and_purged() {
        let deleted = ResourceDeleted {
            id: uuid::Uuid::nil(),
            name: "posts",
            purged: true,
        };

        let value = serde_json::to_value(&deleted).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["id", "name", "purged"]);
        assert_eq!(object["purged"], json!(true));
    }

    #[test]
    fn binding_attached_serializes_flat_with_no_binding_key() {
        let field = sample_field();
        let attached = BindingAttached {
            binding: &field,
            index: Some("idx_posts_data_title"),
        };

        let value = serde_json::to_value(&attached).unwrap();
        let object = value.as_object().unwrap();

        assert!(
            object.get("binding").is_none(),
            "expected a flat object, found a nested \"binding\" key: {value}"
        );
        assert_eq!(object["name"], json!("title"));
        assert_eq!(object["index"], json!("idx_posts_data_title"));
    }

    #[test]
    fn binding_attached_index_is_null_when_none() {
        let field = sample_field();
        let attached = BindingAttached {
            binding: &field,
            index: None,
        };

        let value = serde_json::to_value(&attached).unwrap();

        assert_eq!(value["index"], serde_json::Value::Null);
    }

    #[test]
    fn binding_updated_matches_binding_attached_shape() {
        let field = sample_field();
        let updated = BindingUpdated {
            binding: &field,
            index: Some("idx_posts_data_title"),
        };

        let value = serde_json::to_value(&updated).unwrap();
        let object = value.as_object().unwrap();

        assert!(object.get("binding").is_none());
        assert_eq!(object["name"], json!("title"));
    }

    #[test]
    fn binding_detached_has_exactly_four_keys() {
        let detached = BindingDetached {
            field_id: uuid::Uuid::nil(),
            name: "title",
            resource: "posts",
            index_dropped: true,
        };

        let value = serde_json::to_value(&detached).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["field_id", "index_dropped", "name", "resource"]);
        assert_eq!(object["index_dropped"], json!(true));
    }

    #[test]
    fn resource_row_with_no_description_serializes_the_key_as_null() {
        let resource = sample_resource();

        let value = serde_json::to_value(&resource).unwrap();

        assert!(
            value.as_object().unwrap().contains_key("description"),
            "the description key must be present so agents can rely on it, not omitted"
        );
        assert_eq!(value["description"], serde_json::Value::Null);
    }

    #[test]
    fn timestamps_serialize_as_rfc3339_strings() {
        let resource = sample_resource();

        let value = serde_json::to_value(&resource).unwrap();

        // Confirms chrono's actual `Serialize` output for `DateTime<Utc>`
        // (RFC3339 with a `Z` suffix), not an assumed format.
        assert_eq!(value["created_at"], json!(TIMESTAMP));
        assert_eq!(value["updated_at"], json!(TIMESTAMP));
    }

    #[test]
    fn list_shape_is_a_bare_array_that_serializes_empty_as_bracket_bracket() {
        let rows: Vec<database::db::ResourceRow> = Vec::new();

        let value = serde_json::to_value(&rows).unwrap();

        assert_eq!(value, json!([]));
    }
}
