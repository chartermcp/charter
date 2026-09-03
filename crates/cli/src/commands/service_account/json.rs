//! `--json` output shapes for `charter service-account`. Dedicated wrappers
//! so listings never leak `token_hash`, and CLI keys stay `snake_case`.

use serde::Serialize;

/// `--json` shape for `service-account` create, ls, enable, and disable.
#[derive(Serialize)]
pub(super) struct AccountJson<'a> {
    pub id: uuid::Uuid,
    pub name: &'a str,
    pub description: Option<&'a str>,
    pub role: &'a str,
    pub disabled: bool,
}

impl<'a> From<&'a db::auth::ServiceAccountRow> for AccountJson<'a> {
    fn from(row: &'a db::auth::ServiceAccountRow) -> Self {
        Self {
            id: row.id,
            name: &row.name,
            description: row.description.as_deref(),
            role: &row.role,
            disabled: row.disabled,
        }
    }
}

/// `--json` shape for `service-account delete`.
#[derive(Serialize)]
pub(super) struct AccountDeleted<'a> {
    pub id: uuid::Uuid,
    pub name: &'a str,
}

/// `--json` shape for `service-account key create`. The plaintext is here
/// because this is the only time it exists anywhere.
#[derive(Serialize)]
pub(super) struct KeyCreated<'a> {
    pub id: uuid::Uuid,
    pub account: &'a str,
    pub name: Option<&'a str>,
    pub key: &'a str,
}

/// `--json` shape for `service-account key ls`. Omits `token_hash`.
#[derive(Serialize)]
pub(super) struct KeyListItem<'a> {
    pub id: uuid::Uuid,
    pub token_prefix: &'a str,
    pub name: Option<&'a str>,
    pub enabled: bool,
}

/// `--json` shape for `service-account key revoke`.
#[derive(Serialize)]
pub(super) struct KeyRevoked {
    pub id: uuid::Uuid,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn account_deleted_has_exactly_id_and_name() {
        let deleted = AccountDeleted {
            id: uuid::Uuid::nil(),
            name: "ci",
        };

        let value = serde_json::to_value(&deleted).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["id", "name"]);
        assert_eq!(object["name"], json!("ci"));
    }

    #[test]
    fn account_json_keeps_a_null_description() {
        let account = AccountJson {
            id: uuid::Uuid::nil(),
            name: "ci",
            description: None,
            role: "agent",
            disabled: false,
        };

        let value = serde_json::to_value(&account).unwrap();
        let object = value.as_object().unwrap();

        assert!(
            object.contains_key("description"),
            "the description key must be present so agents can rely on it, not omitted"
        );
        assert_eq!(object["description"], serde_json::Value::Null);
    }

    #[test]
    fn account_list_empty_serializes_as_a_bare_array() {
        let rows: Vec<AccountJson<'_>> = Vec::new();

        let value = serde_json::to_value(&rows).unwrap();

        assert_eq!(value, json!([]));
    }

    #[test]
    fn key_list_item_omits_the_token_hash() {
        let item = KeyListItem {
            id: uuid::Uuid::nil(),
            token_prefix: "chr_ab",
            name: Some("deploy"),
            enabled: true,
        };

        let value = serde_json::to_value(&item).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["enabled", "id", "name", "token_prefix"]);
        assert!(
            object.get("token_hash").is_none() && object.get("tokenHash").is_none(),
            "the hash must not appear in a key listing, got: {value}"
        );
    }

    #[test]
    fn key_created_carries_the_plaintext_once() {
        let created = KeyCreated {
            id: uuid::Uuid::nil(),
            account: "ci",
            name: Some("deploy"),
            key: "chr_secret",
        };

        let value = serde_json::to_value(&created).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["account", "id", "key", "name"]);
        assert_eq!(object["key"], json!("chr_secret"));
        assert!(object.get("token_hash").is_none());
    }

    #[test]
    fn key_revoked_has_exactly_id() {
        let revoked = KeyRevoked {
            id: uuid::Uuid::nil(),
        };

        let value = serde_json::to_value(&revoked).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["id"]);
    }
}
