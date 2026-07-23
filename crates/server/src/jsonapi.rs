//! JSON:API document shaping: the response envelope plus helpers to project a
//! [`db::Record`] into a sparse-fieldset [`JsonApiResource`].

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub(crate) struct JsonApiDocument {
    pub(crate) data: Vec<JsonApiResource>,
}

#[derive(Serialize)]
pub(crate) struct JsonApiResource {
    #[serde(rename = "type")]
    pub(crate) resource_type: String,
    pub(crate) id: String,
    pub(crate) attributes: HashMap<String, Value>,
}

/// Filter a jsonb object down to only the requested keys.
/// `fields: None` means "return everything" (default JSON:API behavior).
/// `fields: Some(&[...])` implements sparse fieldsets, e.g. ?fields[products]=name,price
pub(crate) fn filter_attributes(data: Value, fields: Option<&[String]>) -> HashMap<String, Value> {
    // Any non-object JSON value (Null, Bool, Number, String, Array) has no
    // attributes to expose, so it collapses to the same empty-map case.
    #[allow(clippy::wildcard_enum_match_arm)]
    let Value::Object(obj) = data else {
        return HashMap::new(); // data column wasn't a JSON object
    };
    match fields {
        Some(wanted) => obj
            .into_iter()
            .filter(|(key, _)| wanted.iter().any(|w| w == key))
            .collect(),
        None => obj.into_iter().collect(),
    }
}

/// Build a `JsonApiResource` from a `db::Record`.
pub(crate) fn record_to_resource(table: &str, rec: db::Record) -> JsonApiResource {
    JsonApiResource {
        resource_type: table.to_owned(),
        id: rec.id.to_string(),
        attributes: filter_attributes(rec.data, None),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::filter_attributes;
    use serde_json::json;

    #[test]
    fn none_fields_returns_all_keys() {
        let data = json!({"a": 1, "b": 2, "c": 3});
        let attrs = filter_attributes(data, None);
        assert_eq!(attrs.len(), 3);
        assert_eq!(attrs.get("a"), Some(&json!(1)));
        assert_eq!(attrs.get("b"), Some(&json!(2)));
        assert_eq!(attrs.get("c"), Some(&json!(3)));
    }

    #[test]
    fn some_fields_returns_only_requested_keys() {
        let data = json!({"a": 1, "b": 2, "c": 3});
        let wanted = vec!["a".to_owned()];
        let attrs = filter_attributes(data, Some(&wanted));
        assert_eq!(attrs.len(), 1);
        assert_eq!(attrs.get("a"), Some(&json!(1)));
        assert_eq!(attrs.get("b"), None);
    }

    #[test]
    fn non_object_value_returns_empty_map() {
        let data = json!("just a string");
        let attrs = filter_attributes(data, None);
        assert!(attrs.is_empty());
    }
}
