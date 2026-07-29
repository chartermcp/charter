/// Deserialize helper for the 3-state PATCH encoding.
///
/// Outer `None` = key absent (leave unchanged), `Some(None)` = key present
/// as JSON `null` (clear to SQL NULL), `Some(Some(v))` = key present with a
/// value.
///
/// A plain derive on `Option<Option<T>>` cannot make this distinction: the
/// outer `Option`'s `Deserialize` impl treats a JSON `null` token as
/// `visit_none()` regardless of `T`, collapsing `Some(None)` into `None`.
/// Pairing this with `#[serde(default)]` restores it — `default` covers the
/// missing-key case, and this function only runs when the key is present.
pub fn some<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    use crate::{UpdateFieldInput, UpdateResourceInput};

    #[test]
    fn key_absent_is_outer_none() {
        let input: UpdateResourceInput = serde_json::from_str("{}").expect("deserializes");
        assert_eq!(input.description, None);
    }

    #[test]
    fn key_present_as_null_is_some_none() {
        let input: UpdateResourceInput =
            serde_json::from_str(r#"{"description": null}"#).expect("deserializes");
        assert_eq!(input.description, Some(None));
    }

    #[test]
    fn key_present_with_value_is_some_some() {
        let input: UpdateResourceInput =
            serde_json::from_str(r#"{"description": "hi"}"#).expect("deserializes");
        assert_eq!(input.description, Some(Some("hi".to_owned())));
    }

    #[test]
    fn field_display_name_key_absent_is_outer_none() {
        let input: UpdateFieldInput = serde_json::from_str("{}").expect("deserializes");
        assert_eq!(input.display_name, None);
    }

    #[test]
    fn field_display_name_key_present_as_null_is_some_none() {
        let input: UpdateFieldInput =
            serde_json::from_str(r#"{"display_name": null}"#).expect("deserializes");
        assert_eq!(input.display_name, Some(None));
    }

    #[test]
    fn field_display_name_key_present_with_value_is_some_some() {
        let input: UpdateFieldInput =
            serde_json::from_str(r#"{"display_name": "Title"}"#).expect("deserializes");
        assert_eq!(input.display_name, Some(Some("Title".to_owned())));
    }
}
