//! `--json` output shapes for `charter admin`. Wrappers exist where the
//! shape on the wire differs from `db::auth::AdminRow` (identities on
//! list; no password hash; `snake_case` keys matching the rest of the CLI).

use serde::Serialize;

/// `--json` shape for `admin ls`.
#[derive(Serialize)]
pub(super) struct AdminListItem<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
    pub name: &'a str,
    pub disabled: bool,
    pub identities: Vec<IdentityRef<'a>>,
}

/// One bound IdP identity, as listed under `--json`.
#[derive(Serialize)]
pub(super) struct IdentityRef<'a> {
    pub issuer: &'a str,
    pub subject: &'a str,
}

/// `--json` shape for `admin create` and enable/disable.
#[derive(Serialize)]
pub(super) struct AdminCreated<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
    pub name: &'a str,
    pub disabled: bool,
}

/// `--json` shape for `admin link-identity`.
#[derive(Serialize)]
pub(super) struct IdentityLinked<'a> {
    pub email: &'a str,
    pub issuer: &'a str,
    pub subject: &'a str,
}

/// `--json` shape for `admin delete`.
#[derive(Serialize)]
pub(super) struct AdminDeleted<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn admin_deleted_has_exactly_id_and_email() {
        let deleted = AdminDeleted {
            id: uuid::Uuid::nil(),
            email: "jane@example.com",
        };

        let value = serde_json::to_value(&deleted).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["email", "id"]);
        assert_eq!(object["email"], json!("jane@example.com"));
        assert_eq!(object["id"], json!(uuid::Uuid::nil()));
    }

    #[test]
    fn admin_created_has_id_email_name_and_disabled() {
        let created = AdminCreated {
            id: uuid::Uuid::nil(),
            email: "jane@example.com",
            name: "Jane Doe",
            disabled: false,
        };

        let value = serde_json::to_value(&created).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["disabled", "email", "id", "name"]);
        assert_eq!(object["disabled"], json!(false));
    }

    #[test]
    fn admin_list_empty_serializes_as_a_bare_array() {
        let rows: Vec<AdminListItem<'_>> = Vec::new();

        let value = serde_json::to_value(&rows).unwrap();

        assert_eq!(value, json!([]));
    }

    #[test]
    fn admin_list_item_nests_identities() {
        let item = AdminListItem {
            id: uuid::Uuid::nil(),
            email: "jane@example.com",
            name: "Jane Doe",
            disabled: false,
            identities: vec![IdentityRef {
                issuer: "https://idp.example",
                subject: "abc",
            }],
        };

        let value = serde_json::to_value(&item).unwrap();

        assert_eq!(
            value["identities"][0]["issuer"],
            json!("https://idp.example")
        );
        assert_eq!(value["identities"][0]["subject"], json!("abc"));
        assert_eq!(value["disabled"], json!(false));
    }
}
