//! Wire-format DTOs for the MCP tool surface, and their conversions to/from
//! the registry's `kernel::types::*Input` DTOs and the port's `database::db::*Row` types.
//!
//! No filter/sort coercion logic lives here (that's [`super::query`]) and no
//! error mapping (that's [`super::errors`]).

use chrono::{DateTime, Utc};
use database::db::Record;
use kernel::types::Patch;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// A record as returned by the tools.
///
/// Mirrors [`database::db::Record`] minus `deleted_at`, which is always null here: the read
/// paths on the port skip soft-deleted rows entirely.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RecordOut {
    /// Primary key of the record.
    pub id: Uuid,
    /// When the record was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the record was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
    /// The record's user-defined fields, as a JSON object.
    pub data: Value,
}

impl From<Record> for RecordOut {
    fn from(record: Record) -> Self {
        Self {
            id: record.id,
            created_at: record.created_at,
            updated_at: record.updated_at,
            data: record.data,
        }
    }
}

/// Arguments for `get_record`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetRecordParams {
    /// Resource to read from, e.g. "contacts". Use the resource name as it
    /// appears in the API, not the physical table name.
    pub table: String,
    /// UUID of the record to fetch.
    pub id: Uuid,
}

/// Result of `get_record`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GetRecordResult {
    /// Echo of the requested resource.
    pub table: String,
    /// False when no live record has this id — either it never existed or it was
    /// soft-deleted.
    pub found: bool,
    /// The record, or null when `found` is false.
    pub record: Option<RecordOut>,
}

/// Arguments for `list_records`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListRecordsParams {
    /// Resource to list, e.g. "contacts". Use the resource name as it appears in
    /// the API, not the physical table name.
    pub table: String,
    /// Conditions to apply, combined with AND. Omit for no filtering.
    #[serde(default)]
    pub filters: Vec<FilterParam>,
    /// Sort order. Defaults to newest-created first.
    #[serde(default)]
    pub sort: Option<SortParam>,
    /// Maximum records to return, from 1 to 1000. Defaults to 100; larger values
    /// are clamped to 1000 rather than rejected.
    #[serde(default)]
    pub limit: Option<i64>,
    /// Records to skip, for paging. Defaults to 0.
    #[serde(default)]
    pub offset: Option<i64>,
}

/// Result of `list_records`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListRecordsResult {
    /// Echo of the requested resource.
    pub table: String,
    /// How many records are in `records`.
    pub returned: usize,
    /// The limit actually applied, after defaulting and clamping.
    pub limit: i64,
    /// The offset actually applied.
    pub offset: i64,
    /// True when a full page came back, meaning another page may exist. Fetch it
    /// by re-running with `offset` advanced by `limit`.
    pub has_more: bool,
    /// The matching records.
    pub records: Vec<RecordOut>,
}

/// One condition against a key inside a record's `data` object.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FilterParam {
    /// Field to compare, named as it appears inside `data`. Must start with a
    /// letter or underscore and contain only letters, digits, and underscores.
    pub field: String,
    /// Comparison to apply.
    pub op: FilterOp,
    /// Value to compare against. Omit it for `is_null` and `is_not_null`; pass a
    /// JSON array for `in` and `nin`; pass a plain string for the text-matching
    /// operators. `contains`, `starts_with`, and `ends_with` escape SQL wildcards
    /// for you, so pass the literal text and no `%`.
    #[serde(default)]
    pub value: Option<Value>,
    /// How to interpret the stored field when comparing. Inferred from the JSON
    /// type of `value` when omitted (string to text, number to number, boolean to
    /// boolean). Set it to "timestamp" to range-compare RFC 3339 datetimes, which
    /// otherwise compare as text.
    #[serde(default)]
    pub kind: Option<ValueKind>,
}

/// Comparison operators, matching the `field__op=value` grammar of the HTTP API.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    /// Equal to `value`.
    Eq,
    /// Not equal to `value`.
    Neq,
    /// Greater than `value`.
    Gt,
    /// Greater than or equal to `value`.
    Gte,
    /// Less than `value`.
    Lt,
    /// Less than or equal to `value`.
    Lte,
    /// One of the values in the `value` array.
    In,
    /// None of the values in the `value` array.
    Nin,
    /// The field is absent from `data`. Takes no `value`.
    IsNull,
    /// The field is present in `data`. Takes no `value`.
    IsNotNull,
    /// Case-sensitive SQL LIKE. `value` is a raw pattern — you own the `%` and `_`
    /// wildcards. Prefer `contains` / `starts_with` / `ends_with`.
    Like,
    /// Case-insensitive SQL ILIKE. `value` is a raw pattern, as with `like`.
    Ilike,
    /// Case-insensitive substring match. Wildcards in `value` are escaped.
    Contains,
    /// Case-insensitive prefix match. Wildcards in `value` are escaped.
    StartsWith,
    /// Case-insensitive suffix match. Wildcards in `value` are escaped.
    EndsWith,
}

/// How a field's stored JSON value is cast before comparing.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueKind {
    /// Compare as text. The default, and the only option for string fields.
    Text,
    /// Compare numerically, so `gt`/`lt` order 9 before 10.
    Number,
    /// Compare as a boolean.
    Boolean,
    /// Compare as an RFC 3339 timestamp, so `gt`/`lt` order chronologically.
    Timestamp,
}

/// Sort order for `list_records`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SortParam {
    /// Field to sort by, named as it appears inside `data`.
    pub field: String,
    /// Direction. Defaults to ascending.
    #[serde(default)]
    pub direction: SortDirection,
    /// How to interpret the field when ordering. Defaults to text, which sorts
    /// numbers lexically — set "number" or "timestamp" when that matters.
    #[serde(default)]
    pub kind: Option<ValueKind>,
}

/// Sort direction. Records with the field missing sort last either way.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    /// Smallest / earliest first.
    #[default]
    Asc,
    /// Largest / latest first.
    Desc,
}

fn default_relation_field() -> String {
    "id".to_owned()
}

/// Target of a `relation`-typed field's relationship.
///
/// Shaped as its own object (rather than a raw JSON blob) so the tool schema
/// documents `resource`/`field`/`type` individually instead of showing an
/// opaque, undocumented object.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RelationParam {
    /// Name of the resource this field relates to.
    pub resource: String,
    /// Target field on the related resource. Defaults to `"id"`.
    #[serde(default = "default_relation_field")]
    pub field: String,
    /// Cardinality: `many-to-one`, `one-to-one`, `one-to-many`, or `many-to-many`.
    #[serde(rename = "type")]
    pub cardinality: String,
    /// Soft-delete policy when the related row is deleted: `cascade` (default),
    /// `restrict`, or `none`. Omit for cascade.
    #[serde(default, alias = "onDelete")]
    pub on_delete: Option<String>,
}

impl RelationParam {
    /// Shape into the jsonb object `database::registry::Fields` expects under `relations`.
    fn into_value(self) -> Value {
        let mut obj = json!({
            "resource": self.resource,
            "field": self.field,
            "type": self.cardinality,
        });
        if let Some(on_delete) = self.on_delete {
            if let Some(map) = obj.as_object_mut() {
                map.insert("onDelete".to_owned(), Value::String(on_delete));
            }
        }
        obj
    }
}

/// Arguments for `create_resource`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateResourceParams {
    /// Name of the new resource, used as its identifier everywhere else in
    /// this tool surface (the `table`/`resource` arguments). Must start
    /// with a letter or underscore and contain only letters, digits, and
    /// underscores; 63 characters or fewer.
    pub name: String,
    /// Human-readable description of what the resource is for. Omit for
    /// none.
    #[serde(default)]
    pub description: Option<String>,
    /// Whether the resource is exposed through the API. Defaults to `true`.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Whether writes to the resource are rejected. Defaults to `false`.
    #[serde(default)]
    pub read_only: Option<bool>,
    /// Whether unauthenticated callers may read the resource. Defaults to
    /// `false`.
    #[serde(default)]
    pub allow_anonymous_access: Option<bool>,
}

impl From<CreateResourceParams> for kernel::types::CreateResourceInput {
    fn from(params: CreateResourceParams) -> Self {
        Self {
            name: params.name,
            description: params.description,
            enabled: params.enabled,
            read_only: params.read_only,
            allow_anonymous_access: params.allow_anonymous_access,
        }
    }
}

/// Arguments for `update_resource`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdateResourceParams {
    /// Resource to update, by name or UUID.
    pub resource: String,
    /// New description. Omit to leave unchanged; pass `null` to clear.
    #[serde(default)]
    pub description: Patch<String>,
    /// Whether the resource is exposed through the API. Omit to leave
    /// unchanged.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Whether writes to the resource are rejected. Omit to leave
    /// unchanged.
    #[serde(default)]
    pub read_only: Option<bool>,
    /// Whether unauthenticated callers may read the resource. Omit to
    /// leave unchanged.
    #[serde(default)]
    pub allow_anonymous_access: Option<bool>,
}

impl From<UpdateResourceParams> for kernel::types::UpdateResourceInput {
    fn from(params: UpdateResourceParams) -> Self {
        Self {
            description: params.description,
            enabled: params.enabled,
            read_only: params.read_only,
            allow_anonymous_access: params.allow_anonymous_access,
        }
    }
}

/// Result of `update_resource`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdateResourceResult {
    /// False when no resource matches — since `resource` is already
    /// resolved to an id before the update runs, this only happens if the
    /// resource was deleted between the two calls.
    pub found: bool,
    /// The updated resource, or null when `found` is false.
    pub resource: Option<ResourceOut>,
}

/// Arguments for `delete_resource`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeleteResourceParams {
    /// Resource to delete, by name or UUID.
    pub resource: String,
    /// Must be `true`: deleting a resource drops its data table, destroying
    /// every record in it. Required, with no default — a call that leaves it
    /// out is rejected rather than treated as a yes.
    pub confirm: bool,
}

/// Arguments for `create_field`.
///
/// Defines a reusable field, not yet attached to any resource — follow up
/// with `attach_field` to bind it to one with per-resource rules.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateFieldParams {
    /// Field name, as it will appear as a key inside each record's `data`
    /// object. Must start with a letter or underscore and contain only
    /// letters, digits, and underscores; 63 characters or fewer.
    pub name: String,
    /// One of "string", "number", "boolean", "datetime", "timestamp",
    /// "json", "uuid", "text", "enum", "relation".
    #[serde(rename = "type")]
    pub field_type: String,
    /// Human-readable label for the field. Omit for none.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Human-readable description of what the field holds. Omit for none.
    #[serde(default)]
    pub description: Option<String>,
    /// MIME type hint for the field's stored value (e.g. for a file/blob
    /// field). Omit for none.
    #[serde(default)]
    pub content_type: Option<String>,
    /// Allowed values. Required and non-empty when `type` is "enum";
    /// ignored otherwise.
    #[serde(default)]
    pub enum_values: Option<Vec<String>>,
    /// Target of the relationship. Required when `type` is "relation";
    /// ignored otherwise.
    #[serde(default)]
    pub relations: Option<RelationParam>,
}

impl CreateFieldParams {
    /// Shape into the registry's create DTO.
    pub(crate) fn into_input(self) -> kernel::types::CreateFieldInput {
        kernel::types::CreateFieldInput {
            name: self.name,
            field_type: self.field_type,
            display_name: self.display_name,
            description: self.description,
            content_type: self.content_type,
            enum_values: self.enum_values,
            relations: self.relations.map(RelationParam::into_value),
        }
    }
}

/// Arguments for `update_field`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdateFieldParams {
    /// UUID of the field to update.
    pub field_id: Uuid,
    /// New field type, one of "string", "number", "boolean", "datetime",
    /// "timestamp", "json", "uuid", "text", "enum", "relation". Validation
    /// of `enum_values`/`relations` is checked against this when present,
    /// or against the field's current type otherwise. Omit to leave
    /// unchanged.
    #[serde(default, rename = "type")]
    pub field_type: Option<String>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default)]
    pub display_name: Patch<String>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default)]
    pub description: Patch<String>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default)]
    pub content_type: Patch<String>,
    /// Omit to leave unchanged. This column has no PATCH-clear state — pass
    /// a value or omit the key.
    #[serde(default)]
    pub enum_values: Option<Vec<String>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default)]
    pub relations: Patch<RelationParam>,
}

impl From<UpdateFieldParams> for kernel::types::UpdateFieldInput {
    fn from(params: UpdateFieldParams) -> Self {
        Self {
            field_type: params.field_type,
            display_name: params.display_name,
            description: params.description,
            content_type: params.content_type,
            enum_values: params.enum_values,
            relations: params.relations.map(RelationParam::into_value),
        }
    }
}

/// Result of `update_field`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdateFieldResult {
    /// False when no field matches `field_id`.
    pub found: bool,
    /// The updated field, or null when `found` is false.
    pub field: Option<FieldOut>,
}

/// Arguments for `delete_field`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeleteFieldParams {
    /// UUID of the field to delete.
    pub field_id: Uuid,
    /// Must be `true`: the definition and its type, labels, enum values, and
    /// relation target are gone for good. Required, with no default — a call
    /// that leaves it out is rejected rather than treated as a yes.
    pub confirm: bool,
}

/// Arguments for `list_resource_fields`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ListResourceFieldsParams {
    /// Resource to list bindings for, by name or UUID.
    pub resource: String,
}

/// Result of `list_resource_fields`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListResourceFieldsResult {
    /// False when no resource matches `resource`.
    pub found: bool,
    /// The resource's field bindings, or empty when `found` is false.
    pub fields: Vec<ResourceFieldOut>,
}

/// Arguments for `attach_field`.
///
/// Binds an existing field definition onto a resource with per-resource
/// rules.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AttachFieldParams {
    /// Resource to attach the field to, by name or UUID.
    pub resource: String,
    /// Field definition to attach, by name or UUID.
    pub field: String,
    /// Whether the field must be present on every record. Defaults to
    /// `false`.
    #[serde(default)]
    pub required: Option<bool>,
    /// Whether records can be sorted by this field. Defaults to `false`.
    #[serde(default)]
    pub sortable: Option<bool>,
    /// Whether records can be filtered by this field. Defaults to `false`.
    #[serde(default)]
    pub searchable: Option<bool>,
    /// Whether the field's value must be unique across the resource.
    /// Defaults to `false`.
    #[serde(default)]
    pub unique: Option<bool>,
    /// Default value applied when a record omits this field. Omit for
    /// none.
    #[serde(default)]
    pub default_value: Option<Value>,
    /// Extra validation rules applied to the field's value on write. Omit
    /// for none.
    #[serde(default)]
    pub validations: Option<Vec<Value>>,
    /// Description of how the field's value is computed, for generated
    /// fields. Omit for none.
    #[serde(default)]
    pub generated_from: Option<Value>,
}

impl AttachFieldParams {
    /// Shape into the registry's attach DTO. `resource` is dropped here
    /// because it's consumed separately to address
    /// `database::registry::ResourceFields::attach`.
    pub(crate) fn into_input(self) -> kernel::types::AttachFieldInput {
        kernel::types::AttachFieldInput {
            field: self.field,
            required: self.required,
            sortable: self.sortable,
            searchable: self.searchable,
            unique: self.unique,
            default_value: self.default_value,
            validations: self.validations,
            generated_from: self.generated_from,
        }
    }
}

/// Arguments for `update_resource_field`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdateResourceFieldParams {
    /// Resource the binding belongs to, by name or UUID.
    pub resource: String,
    /// Field definition the binding attaches, by name or UUID.
    pub field: String,
    /// Omit to leave unchanged.
    #[serde(default)]
    pub required: Option<bool>,
    /// Omit to leave unchanged.
    #[serde(default)]
    pub sortable: Option<bool>,
    /// Omit to leave unchanged.
    #[serde(default)]
    pub searchable: Option<bool>,
    /// Omit to leave unchanged.
    #[serde(default)]
    pub unique: Option<bool>,
    /// Omit to leave unchanged. This column has no PATCH-clear state — pass
    /// a value or omit the key.
    #[serde(default)]
    pub default_value: Option<Value>,
    /// Omit to leave unchanged. This column has no PATCH-clear state — pass
    /// a value or omit the key.
    #[serde(default)]
    pub validations: Option<Vec<Value>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default)]
    pub generated_from: Patch<Value>,
}

impl UpdateResourceFieldParams {
    /// Shape into the registry's update DTO. `resource`/`field` are dropped
    /// here because they're consumed separately to address
    /// `database::registry::ResourceFields::update`.
    pub(crate) fn into_input(self) -> kernel::types::UpdateResourceFieldInput {
        kernel::types::UpdateResourceFieldInput {
            required: self.required,
            sortable: self.sortable,
            searchable: self.searchable,
            unique: self.unique,
            default_value: self.default_value,
            validations: self.validations,
            generated_from: self.generated_from,
        }
    }
}

/// Result of `update_resource_field`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdateResourceFieldResult {
    /// False when no binding matches `resource`/`field`.
    pub found: bool,
    /// The updated binding, or null when `found` is false.
    pub field: Option<ResourceFieldOut>,
}

/// Arguments for `detach_field`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DetachFieldParams {
    /// Resource to detach the field from, by name or UUID.
    pub resource: String,
    /// Field definition to detach, by name or UUID.
    pub field: String,
    /// Must be `true`: this resource's rules for the field, and the field's
    /// database index, are dropped. Required, with no default — a call that
    /// leaves it out is rejected rather than treated as a yes.
    pub confirm: bool,
}

/// Arguments for `grant_permission`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GrantPermissionParams {
    /// Resource the permission applies to, by name or UUID.
    pub resource: String,
    /// Role this permission grants access to. Free text — there is no
    /// roles table, so any string your auth layer produces as a role is
    /// valid (e.g. "editor", "admin").
    pub role: String,
    /// Action this permission allows: "create", "read", "update", or
    /// "delete".
    pub action: String,
    /// Field names this permission covers. Empty means the grant covers no
    /// fields, which functionally denies the action.
    #[serde(default)]
    pub fields: Vec<String>,
    /// Row-level filter conditions restricting which records the grant
    /// applies to. Omit for no restriction.
    #[serde(default)]
    pub filters: Option<Vec<Value>>,
    /// Extra authorization checks evaluated alongside the grant. Omit for
    /// none.
    #[serde(default)]
    pub checks: Option<Vec<Value>>,
}

impl GrantPermissionParams {
    /// Shape into the registry's create DTO once `resource` is resolved to an id.
    pub(crate) fn into_input(self, resource_id: Uuid) -> kernel::types::CreatePermissionInput {
        kernel::types::CreatePermissionInput {
            resource_id,
            role: self.role,
            action: self.action,
            fields: self.fields,
            filters: self.filters,
            checks: self.checks,
        }
    }
}

/// Arguments for `update_permission`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdatePermissionParams {
    /// UUID of the permission to update.
    pub permission_id: Uuid,
    /// New role. Omit to leave unchanged.
    #[serde(default)]
    pub role: Option<String>,
    /// New action: "create", "read", "update", or "delete". Omit to leave
    /// unchanged.
    #[serde(default)]
    pub action: Option<String>,
    /// New field list, replacing the existing one entirely. Omit to leave
    /// unchanged.
    #[serde(default)]
    pub fields: Option<Vec<String>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default)]
    pub filters: Patch<Vec<Value>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default)]
    pub checks: Patch<Vec<Value>>,
}

impl From<UpdatePermissionParams> for kernel::types::UpdatePermissionInput {
    fn from(params: UpdatePermissionParams) -> Self {
        Self {
            role: params.role,
            action: params.action,
            fields: params.fields,
            filters: params.filters,
            checks: params.checks,
        }
    }
}

/// Result of `update_permission`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdatePermissionResult {
    /// False when no permission matches `permission_id`.
    pub found: bool,
    /// The updated permission, or null when `found` is false.
    pub permission: Option<PermissionOut>,
}

/// Arguments for `delete_permission`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeletePermissionParams {
    /// UUID of the permission to delete.
    pub permission_id: Uuid,
    /// Must be `true`: the grant's field list, row filters, and checks are gone
    /// for good, and callers holding the role lose that access. Required, with
    /// no default — a call that leaves it out is rejected rather than treated as
    /// a yes.
    pub confirm: bool,
}

/// Result of `delete_resource`, `delete_field`, and `delete_permission`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeleteResult {
    /// True when a row was actually removed. False means nothing matched
    /// the given id — deleting an already-deleted or nonexistent row is not
    /// an error.
    pub deleted: bool,
}

/// A resource as returned by the schema tools.
///
/// Mirrors [`database::db::ResourceRow`] field-for-field.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ResourceOut {
    /// Primary key of the resource.
    pub id: Uuid,
    /// The resource's name, as used in `table`/`resource` arguments
    /// elsewhere in this tool surface.
    pub name: String,
    /// Human-readable description, if any.
    pub description: Option<String>,
    /// Whether the resource is exposed through the API.
    pub enabled: bool,
    /// Whether writes to the resource are rejected.
    pub read_only: bool,
    /// Whether unauthenticated callers may read the resource.
    pub allow_anonymous_access: bool,
    /// When the resource was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the resource was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<database::db::ResourceRow> for ResourceOut {
    fn from(row: database::db::ResourceRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            description: row.description,
            enabled: row.enabled,
            read_only: row.read_only,
            allow_anonymous_access: row.allow_anonymous_access,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// A field definition as returned by the schema tools.
///
/// Mirrors [`database::db::FieldRow`] field-for-field. Per-resource rules
/// (`required`, `sortable`, …) aren't here — see [`ResourceFieldOut`].
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FieldOut {
    /// Primary key of the field.
    pub id: Uuid,
    /// Field name, as it appears as a key inside each record's `data`
    /// object.
    pub name: String,
    /// One of "string", "number", "boolean", "datetime", "timestamp",
    /// "json", "uuid", "text", "enum", "relation".
    pub field_type: String,
    /// Human-readable label, if any.
    pub display_name: Option<String>,
    /// Human-readable description, if any.
    pub description: Option<String>,
    /// MIME type hint for the field's stored value, if any.
    pub content_type: Option<String>,
    /// Allowed values, when `field_type` is "enum".
    pub enum_values: Option<Value>,
    /// Target of the relationship, when `field_type` is "relation".
    pub relations: Option<Value>,
    /// When the field was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the field was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<database::db::FieldRow> for FieldOut {
    fn from(row: database::db::FieldRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            field_type: row.field_type,
            display_name: row.display_name,
            description: row.description,
            content_type: row.content_type,
            enum_values: row.enum_values,
            relations: row.relations,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// A resource↔field binding as returned by the schema tools.
///
/// Mirrors [`database::db::ResourceField`] field-for-field: the effective,
/// per-resource view of a field definition joined with its binding's rules.
#[expect(clippy::struct_excessive_bools)] // mirrors the effective-field columns 1:1
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ResourceFieldOut {
    /// Primary key of the binding.
    pub id: Uuid,
    /// UUID of the field definition this binding attaches.
    pub field_id: Uuid,
    /// UUID of the resource the field is attached to.
    pub resource_id: Uuid,
    /// Field name, as it appears as a key inside each record's `data`
    /// object.
    pub name: String,
    /// One of "string", "number", "boolean", "datetime", "timestamp",
    /// "json", "uuid", "text", "enum", "relation".
    pub field_type: String,
    /// Whether the field must be present on every record.
    pub required: bool,
    /// Whether records can be sorted by this field.
    pub sortable: bool,
    /// Whether records can be filtered by this field.
    pub searchable: bool,
    /// Whether the field's value must be unique across the resource.
    pub is_unique: bool,
    /// Human-readable label, if any.
    pub display_name: Option<String>,
    /// Human-readable description, if any.
    pub description: Option<String>,
    /// MIME type hint for the field's stored value, if any.
    pub content_type: Option<String>,
    /// Default value applied when a record omits this field, if any.
    pub default_value: Option<Value>,
    /// Allowed values, when `field_type` is "enum".
    pub enum_values: Option<Value>,
    /// Extra validation rules applied to the field's value on write, if
    /// any.
    pub validations: Option<Value>,
    /// Description of how the field's value is computed, for generated
    /// fields.
    pub generated_from: Option<Value>,
    /// Target of the relationship, when `field_type` is "relation".
    pub relations: Option<Value>,
    /// When the binding was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the binding was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<database::db::ResourceField> for ResourceFieldOut {
    fn from(row: database::db::ResourceField) -> Self {
        Self {
            id: row.id,
            field_id: row.field_id,
            resource_id: row.resource_id,
            name: row.name,
            field_type: row.field_type,
            required: row.required,
            sortable: row.sortable,
            searchable: row.searchable,
            is_unique: row.is_unique,
            display_name: row.display_name,
            description: row.description,
            content_type: row.content_type,
            default_value: row.default_value,
            enum_values: row.enum_values,
            validations: row.validations,
            generated_from: row.generated_from,
            relations: row.relations,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// A permission as returned by the schema tools.
///
/// Mirrors [`database::db::PermissionRow`] field-for-field.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PermissionOut {
    /// Primary key of the permission.
    pub id: Uuid,
    /// UUID of the resource the permission applies to.
    pub resource_id: Uuid,
    /// Role this permission grants access to.
    pub role: String,
    /// Action this permission allows.
    pub action: String,
    /// Field names this permission covers.
    pub fields: Value,
    /// Row-level filter conditions restricting which records the grant
    /// applies to, if any.
    pub filters: Option<Value>,
    /// Extra authorization checks evaluated alongside the grant, if any.
    pub checks: Option<Value>,
    /// When the permission was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the permission was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<database::db::PermissionRow> for PermissionOut {
    fn from(row: database::db::PermissionRow) -> Self {
        Self {
            id: row.id,
            resource_id: row.resource_id,
            role: row.role,
            action: row.action,
            fields: row.fields,
            filters: row.filters,
            checks: row.checks,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// A webhook subscription as returned by the webhook tools.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct WebhookOut {
    /// Primary key of the webhook.
    pub id: Uuid,
    /// Unique name.
    pub name: String,
    /// Delivery URL.
    pub url: String,
    /// Event glob: `*`, `posts.*`, `*.created`, or an exact event name.
    pub event_pattern: String,
    /// Whether deliveries are enqueued.
    pub enabled: bool,
    /// Extra request headers, if any.
    pub headers: Option<Value>,
    /// Retry policy, if any.
    pub retry_config: Option<Value>,
    /// Attribute keys to keep on `before`/`after`; omit for the full record.
    pub field_ids: Option<Value>,
    /// When the webhook was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the webhook was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<database::db::WebhookRow> for WebhookOut {
    fn from(row: database::db::WebhookRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            url: row.url,
            event_pattern: row.event_pattern,
            enabled: row.enabled,
            headers: row.headers,
            retry_config: row.retry_config,
            field_ids: row.field_ids,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// Arguments for `get_webhook`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetWebhookParams {
    /// UUID of the webhook.
    pub webhook_id: Uuid,
}

/// Result of `get_webhook`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GetWebhookResult {
    /// False when no webhook has this id.
    pub found: bool,
    /// The webhook, or null when `found` is false.
    pub webhook: Option<WebhookOut>,
}

/// Result of `list_webhooks`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListWebhooksResult {
    /// The webhooks, ordered by name.
    pub webhooks: Vec<WebhookOut>,
}

/// Arguments for `create_webhook`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CreateWebhookParams {
    /// Unique name.
    pub name: String,
    /// Delivery URL (`http` or `https`).
    pub url: String,
    /// Event glob: `*`, `posts.*`, `*.created`, or an exact event name.
    pub event_pattern: String,
    /// Whether deliveries are enqueued. Defaults to `true`.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Extra request headers sent with every delivery. Omit for none.
    #[serde(default)]
    pub headers: Option<Value>,
    /// Retry policy for failed deliveries. Omit for the server default.
    #[serde(default)]
    pub retry_config: Option<Value>,
    /// Attribute keys to keep on the delivered `before`/`after` payloads.
    /// Omit to deliver the full record.
    #[serde(default)]
    pub field_ids: Option<Value>,
}

/// Arguments for `delete_webhook`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DeleteWebhookParams {
    /// UUID of the webhook to delete.
    pub webhook_id: Uuid,
    /// Must be `true`: the subscription's URL, headers, retry policy, and field
    /// filter are gone for good, and no further events are delivered to it.
    /// Required, with no default — a call that leaves it out is rejected rather
    /// than treated as a yes.
    pub confirm: bool,
}

/// An auth user as returned by the user tools. Omits ban internals.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UserOut {
    /// Primary key of the user.
    pub id: Uuid,
    /// Display name.
    pub name: String,
    /// Login email.
    pub email: String,
    /// The user's role for authorization purposes — the same string a
    /// permission's `role` (see `grant_permission`) is matched against. Null
    /// if the user has no role.
    pub role: Option<String>,
    /// Whether the user is a control-plane operator, independent of `role`.
    pub admin: bool,
    /// When the user was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the user was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<database::db::auth::UserRow> for UserOut {
    fn from(row: database::db::auth::UserRow) -> Self {
        let admin = row.is_admin();
        Self {
            id: row.id,
            name: row.name,
            email: row.email,
            role: row.role,
            admin,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// Arguments for `get_user`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetUserParams {
    /// UUID of the user.
    pub user_id: Uuid,
}

/// Result of `get_user`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GetUserResult {
    /// False when no user has this id.
    pub found: bool,
    /// The user, or null when `found` is false.
    pub user: Option<UserOut>,
}

/// Arguments for `list_users`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListUsersParams {
    /// Maximum users to return, from 1 to 1000. Defaults to 100.
    #[serde(default)]
    pub limit: Option<i64>,
    /// Users to skip, for paging. Defaults to 0.
    #[serde(default)]
    pub offset: Option<i64>,
}

/// Result of `list_users`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListUsersResult {
    /// The matching users, newest-created first.
    pub users: Vec<UserOut>,
}

#[cfg(test)]
mod tests {
    use kernel::types::Patch;
    use serde_json::json;
    use uuid::Uuid;

    use super::{
        CreateResourceParams, DeleteFieldParams, DeletePermissionParams, DeleteResourceParams, DeleteWebhookParams,
        DetachFieldParams, UpdateFieldParams,
    };

    #[test]
    fn create_resource_params_convert_to_the_registry_input() {
        let params = CreateResourceParams {
            name: "posts".to_owned(),
            description: Some("Blog posts".to_owned()),
            enabled: Some(true),
            read_only: None,
            allow_anonymous_access: None,
        };
        let input = kernel::types::CreateResourceInput::from(params);
        assert_eq!(input.name, "posts");
        assert_eq!(input.description.as_deref(), Some("Blog posts"));
        assert_eq!(input.enabled, Some(true));
        assert_eq!(input.read_only, None);
    }

    #[test]
    fn update_field_params_convert_relations_from_object_to_value() {
        let params = UpdateFieldParams {
            field_id: Uuid::nil(),
            field_type: Some("relation".to_owned()),
            display_name: Patch::Unchanged,
            description: Patch::Unchanged,
            content_type: Patch::Unchanged,
            enum_values: None,
            relations: Patch::Set(super::RelationParam {
                resource: "users".to_owned(),
                field: "id".to_owned(),
                cardinality: "many-to-one".to_owned(),
                on_delete: None,
            }),
        };
        let input = kernel::types::UpdateFieldInput::from(params);
        assert_eq!(
            input.relations,
            Patch::Set(json!({
                "resource": "users",
                "field": "id",
                "type": "many-to-one",
            }))
        );
    }

    #[test]
    fn update_field_params_clear_relations_stays_a_clear() {
        let params = UpdateFieldParams {
            field_id: Uuid::nil(),
            field_type: None,
            display_name: Patch::Unchanged,
            description: Patch::Unchanged,
            content_type: Patch::Unchanged,
            enum_values: None,
            relations: Patch::Clear,
        };
        let input = kernel::types::UpdateFieldInput::from(params);
        assert_eq!(input.relations, Patch::Clear);
    }

    #[test]
    fn delete_field_params_carry_the_id_and_the_confirmation() {
        let id = Uuid::nil();
        let params = DeleteFieldParams {
            field_id: id,
            confirm: true,
        };
        assert_eq!(params.field_id, id);
        assert!(params.confirm);
    }

    /// `confirm` deliberately has no `#[serde(default)]`, so a caller that omits
    /// it gets a deserialization error instead of an unasked-for deletion.
    #[test]
    fn omitting_confirm_fails_to_deserialize_every_destructive_params_type() {
        let id = Uuid::nil();
        assert!(serde_json::from_value::<DeleteResourceParams>(json!({ "resource": "widgets" })).is_err());
        assert!(serde_json::from_value::<DeleteFieldParams>(json!({ "field_id": id })).is_err());
        assert!(
            serde_json::from_value::<DetachFieldParams>(json!({ "resource": "widgets", "field": "name" })).is_err()
        );
        assert!(serde_json::from_value::<DeletePermissionParams>(json!({ "permission_id": id })).is_err());
        assert!(serde_json::from_value::<DeleteWebhookParams>(json!({ "webhook_id": id })).is_err());

        // The same payloads with `confirm` present must parse, so the assertions
        // above are about the missing field and nothing else.
        assert!(
            serde_json::from_value::<DeleteResourceParams>(json!({ "resource": "widgets", "confirm": false })).is_ok()
        );
    }
}
