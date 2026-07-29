use schemars::JsonSchema;
use serde::Deserialize;

/// Body of `POST /v1/metadata/resources`.
///
/// Booleans are `Option<bool>` so an absent key falls back to the column
/// default at write time (the caller `COALESCE`s to the SQL default) rather
/// than forcing every request to spell out `enabled: true` etc.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateResourceInput {
    pub name: String,
    pub description: Option<String>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

/// Body of `PATCH /v1/metadata/resources/:id`.
///
/// Every field uses `Option<T>` so only the keys present in the request body
/// are applied to the row; `description` additionally needs the 3-state
/// encoding documented on [`crate::de::some`] because it is nullable.
#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdateResourceInput {
    #[serde(default, deserialize_with = "crate::de::some")]
    pub description: Option<Option<String>>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}
