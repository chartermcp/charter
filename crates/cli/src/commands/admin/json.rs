//! `--json` output shapes for `charter admin`. Dedicated wrappers so a listing
//! carries only what an operator needs, and CLI keys stay `snake_case`.

use serde::Serialize;
use serde_json::{Value, json};

/// `--json` shape for `admin ls`, `admin grant`, and `admin revoke`.
#[derive(Serialize)]
pub(super) struct AdminListItem<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
    pub name: &'a str,
    /// The grant time as an RFC3339 string, or null after a revoke.
    pub admin_since: Value,
}

impl<'a> From<&'a database::db::auth::UserRow> for AdminListItem<'a> {
    fn from(row: &'a database::db::auth::UserRow) -> Self {
        Self {
            id: row.id,
            email: &row.email,
            name: &row.name,
            admin_since: json!(row.admin_since),
        }
    }
}

/// `--json` shape for `admin create`. The key plaintext is here because this is
/// the only time it exists anywhere.
#[derive(Serialize)]
pub(super) struct AdminCreated<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
    pub name: &'a str,
    pub admin_since: Value,
    pub key: &'a str,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const TIMESTAMP: &str = "2026-08-12T03:04:05Z";
    const NIL_ID: &str = "00000000-0000-0000-0000-000000000000";

    // Built via `from_value` rather than a struct literal: this crate has no
    // direct `chrono` dependency, and `UserRow` derives `Deserialize`.
    fn admin_row(admin_since: &Value) -> database::db::auth::UserRow {
        serde_json::from_value(json!({
            "id": NIL_ID,
            "name": "Jane Doe",
            "email": "jane@example.com",
            "email_verified": true,
            "image": null,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
            "role": "admin",
            "banned": false,
            "ban_reason": null,
            "ban_expires": null,
            "admin_since": admin_since,
        }))
        .unwrap()
    }

    #[test]
    fn admin_list_item_carries_the_grant_time_as_rfc3339() {
        let row = admin_row(&json!(TIMESTAMP));

        let value = serde_json::to_value(AdminListItem::from(&row)).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["admin_since", "email", "id", "name"]);
        assert_eq!(object["admin_since"], json!(TIMESTAMP));
        assert_eq!(object["id"], json!(NIL_ID));
    }

    #[test]
    fn a_revoked_admin_keeps_the_admin_since_key_as_null() {
        let row = admin_row(&Value::Null);

        let value = serde_json::to_value(AdminListItem::from(&row)).unwrap();
        let object = value.as_object().unwrap();

        assert!(
            object.contains_key("admin_since"),
            "the key must be present so agents can rely on it, not omitted"
        );
        assert_eq!(object["admin_since"], Value::Null);
    }

    #[test]
    fn admin_created_carries_the_key_once() {
        let created = AdminCreated {
            id: uuid::Uuid::nil(),
            email: "jane@example.com",
            name: "Jane Doe",
            admin_since: json!(TIMESTAMP),
            key: "crt_secret",
        };

        let value = serde_json::to_value(&created).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["admin_since", "email", "id", "key", "name"]);
        assert_eq!(object["key"], json!("crt_secret"));
        assert!(object.get("token_hash").is_none());
    }

    #[test]
    fn admin_list_empty_serializes_as_a_bare_array() {
        let rows: Vec<AdminListItem<'_>> = Vec::new();

        let value = serde_json::to_value(&rows).unwrap();

        assert_eq!(value, json!([]));
    }
}
