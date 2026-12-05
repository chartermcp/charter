//! `--json` output shapes for `charter fields`. `database::db::FieldRow` already
//! derives `Serialize`, so `list`, `view`, `create`, and `update` print it
//! directly; the wrapper here exists only for `delete`, whose wire shape
//! isn't a `FieldRow` at all. There is no local `print` helper — callers use
//! [`crate::json::print`].

use serde::Serialize;

/// `--json` shape for `fields delete`.
#[derive(Serialize)]
pub(super) struct FieldDeleted<'a> {
    pub id: uuid::Uuid,
    pub name: &'a str,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn field_deleted_has_exactly_id_and_name() {
        let deleted = FieldDeleted {
            id: uuid::Uuid::nil(),
            name: "title",
        };

        let value = serde_json::to_value(&deleted).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["id", "name"]);
        assert_eq!(object["name"], json!("title"));
    }
}
