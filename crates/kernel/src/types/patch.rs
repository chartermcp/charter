//! [`Patch`], the 3-state PATCH encoding used by every `Update*Input` DTO.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer};

/// A PATCH field's three states: a key absent from the request body leaves
/// the column alone, present as JSON `null` clears it to SQL NULL, present
/// with a value sets it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Patch<T> {
    /// Key absent from the request body — leave the column as-is.
    #[default]
    Unchanged,
    /// Key present with a value — write it to the column.
    Set(T),
    /// Key present as JSON `null` — clear the column to SQL NULL.
    Clear,
}

impl<T> Patch<T> {
    /// The new value, or `None` for `Unchanged`/`Clear`.
    pub const fn as_set(&self) -> Option<&T> {
        match self {
            Self::Set(v) => Some(v),
            Self::Unchanged | Self::Clear => None,
        }
    }

    /// Splits into the db layer's `(x_set, x_value)` idiom: whether the
    /// column should be written at all, and its new value (`None` clears it).
    pub fn into_sql(self) -> (bool, Option<T>) {
        match self {
            Self::Unchanged => (false, None),
            Self::Set(v) => (true, Some(v)),
            Self::Clear => (true, None),
        }
    }

    /// Applies `f` to a `Set` value; `Unchanged` and `Clear` pass through.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Patch<U> {
        match self {
            Self::Unchanged => Patch::Unchanged,
            Self::Set(v) => Patch::Set(f(v)),
            Self::Clear => Patch::Clear,
        }
    }
}

// Only runs when the key is present — `#[serde(default)]` on the field
// covers the absent case by falling back to `Patch::Unchanged` without ever
// calling this. So all that's left to tell apart here is `null` from a
// value, which is exactly what `Option<T>`'s own `Deserialize` already does.
impl<'de, T> Deserialize<'de> for Patch<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Option::<T>::deserialize(deserializer)?.map_or_else(|| Self::Clear, Self::Set))
    }
}

impl<T: JsonSchema> JsonSchema for Patch<T> {
    fn schema_name() -> Cow<'static, str> {
        format!("Patch_{}", T::schema_name()).into()
    }

    fn schema_id() -> Cow<'static, str> {
        format!("Patch<{}>", T::schema_id()).into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let inner = generator.subschema_for::<T>();
        json_schema!({
            "anyOf": [inner, { "type": "null" }]
        })
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::Patch;

    #[derive(Debug, Deserialize)]
    struct Wrapper {
        #[serde(default)]
        value: Patch<String>,
    }

    #[test]
    fn key_absent_is_unchanged() {
        let w: Wrapper = serde_json::from_str("{}").expect("deserializes");
        assert_eq!(w.value, Patch::Unchanged);
    }

    #[test]
    fn key_present_as_null_is_clear() {
        let w: Wrapper = serde_json::from_str(r#"{"value": null}"#).expect("deserializes");
        assert_eq!(w.value, Patch::Clear);
    }

    #[test]
    fn key_present_with_value_is_set() {
        let w: Wrapper = serde_json::from_str(r#"{"value": "hi"}"#).expect("deserializes");
        assert_eq!(w.value, Patch::Set("hi".to_owned()));
    }

    #[test]
    fn as_set_returns_value_only_for_set() {
        assert_eq!(Patch::Set(1).as_set(), Some(&1));
        assert_eq!(Patch::<i32>::Unchanged.as_set(), None);
        assert_eq!(Patch::<i32>::Clear.as_set(), None);
    }

    #[test]
    fn into_sql_encodes_each_state() {
        assert_eq!(Patch::<i32>::Unchanged.into_sql(), (false, None));
        assert_eq!(Patch::Set(1).into_sql(), (true, Some(1)));
        assert_eq!(Patch::<i32>::Clear.into_sql(), (true, None));
    }

    #[test]
    fn map_transforms_only_set() {
        assert_eq!(Patch::Set(1).map(|n| n + 1), Patch::Set(2));
        assert_eq!(Patch::<i32>::Unchanged.map(|n| n + 1), Patch::Unchanged);
        assert_eq!(Patch::<i32>::Clear.map(|n| n + 1), Patch::Clear);
    }
}
