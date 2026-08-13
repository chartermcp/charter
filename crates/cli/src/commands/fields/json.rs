//! `--json` output shapes for `charter fields`. `db::FieldRow` already
//! derives `Serialize`, so `list` and `view` print it directly; the wrappers
//! here exist only where the shape on the wire differs from that. There is
//! no local `print` helper — callers use [`crate::json::print`].

use serde::Serialize;

/// `--json` shape for `fields create`.
#[derive(Serialize)]
pub(super) struct FieldCreated<'a> {
    #[serde(flatten)]
    pub field: &'a db::FieldRow,
    /// The per-field jsonb index that was provisioned, or `null` if this
    /// field doesn't need one.
    pub index: Option<&'a str>,
}

/// `--json` shape for `fields update`; same shape as create.
#[derive(Serialize)]
pub(super) struct FieldUpdated<'a> {
    #[serde(flatten)]
    pub field: &'a db::FieldRow,
    /// The per-field jsonb index that was provisioned, or `null` if this
    /// field doesn't need one.
    pub index: Option<&'a str>,
}

/// `--json` shape for `fields delete`.
#[derive(Serialize)]
pub(super) struct FieldDeleted<'a> {
    pub id: uuid::Uuid,
    pub name: &'a str,
    pub resource: &'a str,
    pub purged: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // Built via `from_value` rather than a struct literal with a `chrono`
    // value: this crate has no direct `chrono` dependency (only `db` does),
    // and `FieldRow` already derives `Deserialize`, so a JSON fixture round
    // trips through the real type.
    const TIMESTAMP: &str = "2026-08-12T03:04:05Z";
    const NIL_ID: &str = "00000000-0000-0000-0000-000000000000";

    fn sample_field() -> db::FieldRow {
        serde_json::from_value(json!({
            "id": NIL_ID,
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

    #[test]
    fn field_created_serializes_flat_with_no_field_key() {
        let field = sample_field();
        let created = FieldCreated {
            field: &field,
            index: Some("idx_posts_title"),
        };

        let value = serde_json::to_value(&created).unwrap();
        let object = value.as_object().unwrap();

        assert!(
            object.get("field").is_none(),
            "expected a flat object, found a nested \"field\" key: {value}"
        );
        assert_eq!(object["name"], json!("title"));
        assert_eq!(object["index"], json!("idx_posts_title"));
        assert_eq!(object["id"], json!(uuid::Uuid::nil()));
    }

    #[test]
    fn field_created_index_is_null_when_none() {
        let field = sample_field();
        let created = FieldCreated {
            field: &field,
            index: None,
        };

        let value = serde_json::to_value(&created).unwrap();

        assert_eq!(value["index"], serde_json::Value::Null);
    }

    #[test]
    fn field_updated_matches_field_created_shape() {
        let field = sample_field();
        let updated = FieldUpdated {
            field: &field,
            index: Some("idx_posts_title"),
        };

        let value = serde_json::to_value(&updated).unwrap();
        let object = value.as_object().unwrap();

        assert!(object.get("field").is_none());
        assert_eq!(object["name"], json!("title"));
        assert_eq!(object["index"], json!("idx_posts_title"));
    }

    #[test]
    fn field_deleted_has_exactly_four_keys() {
        let deleted = FieldDeleted {
            id: uuid::Uuid::nil(),
            name: "title",
            resource: "posts",
            purged: true,
        };

        let value = serde_json::to_value(&deleted).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["id", "name", "purged", "resource"]);
        assert_eq!(object["purged"], json!(true));
    }
}
