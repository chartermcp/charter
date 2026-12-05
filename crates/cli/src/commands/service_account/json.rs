//! `--json` output shapes for `charter service-account`. Dedicated wrappers so
//! listings carry only what an operator needs, and CLI keys stay `snake_case`.

use serde::Serialize;

/// `--json` shape for `service-account` create, ls, enable, and disable.
#[derive(Serialize)]
pub(super) struct AccountJson<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
    pub name: &'a str,
    pub role: Option<&'a str>,
    pub disabled: bool,
}

impl<'a> From<&'a database::db::auth::UserRow> for AccountJson<'a> {
    fn from(row: &'a database::db::auth::UserRow) -> Self {
        Self {
            id: row.id,
            email: &row.email,
            name: &row.name,
            role: row.role.as_deref(),
            disabled: row.is_actively_banned(),
        }
    }
}

/// `--json` shape for `service-account delete`.
#[derive(Serialize)]
pub(super) struct AccountDeleted<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn account_deleted_has_exactly_id_and_email() {
        let deleted = AccountDeleted {
            id: uuid::Uuid::nil(),
            email: "ci@example.com",
        };

        let value = serde_json::to_value(&deleted).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["email", "id"]);
        assert_eq!(object["email"], json!("ci@example.com"));
    }

    #[test]
    fn account_json_keeps_a_null_role() {
        let account = AccountJson {
            id: uuid::Uuid::nil(),
            email: "ci@example.com",
            name: "ci",
            role: None,
            disabled: false,
        };

        let value = serde_json::to_value(&account).unwrap();
        let object = value.as_object().unwrap();

        assert!(
            object.contains_key("role"),
            "the role key must be present so agents can rely on it, not omitted"
        );
        assert_eq!(object["role"], serde_json::Value::Null);
    }

    #[test]
    fn account_list_empty_serializes_as_a_bare_array() {
        let rows: Vec<AccountJson<'_>> = Vec::new();

        let value = serde_json::to_value(&rows).unwrap();

        assert_eq!(value, json!([]));
    }
}
