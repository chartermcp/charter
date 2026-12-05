//! `--json` output shape for `charter permissions`. `database::db::PermissionRow`
//! already derives `Serialize` and carries every field the CLI needs, so
//! `list`, `view`, `create`, and `update` print it (or a `Vec` of it)
//! directly with no wrapper. `delete` is the only command that needs a shape
//! of its own, since the row no longer exists by the time it prints. There is
//! no local `print` helper — callers use [`crate::json::print`].

use serde::Serialize;

/// `--json` shape for `permissions delete`.
#[derive(Serialize)]
pub(super) struct PermissionDeleted<'a> {
    pub id: uuid::Uuid,
    pub resource: &'a str,
    pub role: &'a str,
    pub action: &'a str,
    /// `true` when this delete removed the last permission row for the
    /// resource, leaving it with no permissions at all.
    pub lockout: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn permission_deleted_has_exactly_five_keys() {
        let deleted = PermissionDeleted {
            id: uuid::Uuid::nil(),
            resource: "posts",
            role: "admin",
            action: "read",
            lockout: false,
        };

        let value = serde_json::to_value(&deleted).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["action", "id", "lockout", "resource", "role"]);
    }

    #[test]
    fn lockout_true_serializes_as_json_boolean_true() {
        let deleted = PermissionDeleted {
            id: uuid::Uuid::nil(),
            resource: "posts",
            role: "admin",
            action: "read",
            lockout: true,
        };

        let value = serde_json::to_value(&deleted).unwrap();

        assert_eq!(value["lockout"], json!(true));
    }

    #[test]
    fn lockout_false_serializes_as_json_boolean_false_not_omitted() {
        let deleted = PermissionDeleted {
            id: uuid::Uuid::nil(),
            resource: "posts",
            role: "admin",
            action: "read",
            lockout: false,
        };

        let value = serde_json::to_value(&deleted).unwrap();
        let object = value.as_object().unwrap();

        assert!(
            object.contains_key("lockout"),
            "lockout must be present even when false, not omitted"
        );
        assert_eq!(value["lockout"], json!(false));
    }

    #[test]
    fn id_serializes_as_a_uuid_string() {
        let id = uuid::Uuid::nil();
        let deleted = PermissionDeleted {
            id,
            resource: "posts",
            role: "admin",
            action: "read",
            lockout: false,
        };

        let value = serde_json::to_value(&deleted).unwrap();

        assert_eq!(value["id"], json!("00000000-0000-0000-0000-000000000000"));
    }
}
