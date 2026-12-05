//! `--json` output shapes for `charter users`.
//!
//! Dedicated wrappers so a listing stays `snake_case` and never includes a
//! password hash. Operator access is `admin_since`, not the `role` column.

use serde::Serialize;

/// `--json` shape for `users` create, ls, view, update, enable, and disable.
#[derive(Serialize)]
pub(super) struct UserJson<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
    pub name: &'a str,
    pub role: Option<&'a str>,
    pub operator: bool,
    pub banned: bool,
}

impl<'a> From<&'a database::db::auth::UserRow> for UserJson<'a> {
    fn from(row: &'a database::db::auth::UserRow) -> Self {
        Self {
            id: row.id,
            email: &row.email,
            name: &row.name,
            role: row.role.as_deref(),
            operator: row.is_admin(),
            banned: row.is_actively_banned(),
        }
    }
}

/// `--json` shape for `users delete`.
#[derive(Serialize)]
pub(super) struct UserDeleted<'a> {
    pub id: uuid::Uuid,
    pub email: &'a str,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TIMESTAMP: &str = "2026-08-12T03:04:05Z";
    const NIL_ID: &str = "00000000-0000-0000-0000-000000000000";

    fn sample(admin_since: Option<&str>) -> database::db::auth::UserRow {
        serde_json::from_value(json!({
            "id": NIL_ID,
            "name": "Jane Doe",
            "email": "jane@example.com",
            "email_verified": true,
            "image": null,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
            "role": "editor",
            "banned": false,
            "ban_reason": null,
            "ban_expires": null,
            "admin_since": admin_since,
        }))
        .unwrap()
    }

    #[test]
    fn a_user_listing_has_no_password_and_marks_operators() {
        let row = sample(Some(TIMESTAMP));
        let value = serde_json::to_value(UserJson::from(&row)).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["banned", "email", "id", "name", "operator", "role"]);
        assert!(object.get("password").is_none(), "{value}");
        assert_eq!(object["operator"], json!(true));
        assert_eq!(object["role"], json!("editor"));
    }

    #[test]
    fn a_user_without_admin_since_is_not_an_operator() {
        let row = sample(None);
        let value = serde_json::to_value(UserJson::from(&row)).unwrap();
        assert_eq!(value["operator"], json!(false));
    }
}
