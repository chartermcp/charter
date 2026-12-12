use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Charter, listing, lookup, message, to_json};
use crate::actions::fields::{self, Binding, FieldInput};
use crate::models::Field;
use crate::support::field_validations;

#[derive(Deserialize, JsonSchema)]
struct FieldRef {
    /// The field id or name.
    field: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
enum RelationKind {
    ManyToOne,
    OneToOne,
    OneToMany,
    ManyToMany,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum OnDelete {
    Cascade,
    Restrict,
    None,
}

/// A relation field's link to another resource.
#[derive(Deserialize, Serialize, JsonSchema)]
struct Relation {
    /// The name of the target resource, or `auth_users`.
    resource: String,
    #[serde(rename = "type")]
    kind: RelationKind,
    /// An optional alias for the relation.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// What happens to dependents on delete. Defaults to `cascade`.
    #[serde(rename = "onDelete", skip_serializing_if = "Option::is_none")]
    on_delete: Option<OnDelete>,
}

#[derive(Deserialize, JsonSchema)]
struct CreateField {
    /// Letters, digits and underscores, starting with a letter. Must be unique among fields.
    name: String,
    /// One of `string`, `text`, `number`, `boolean`, `datetime`, `timestamp`, `uuid`, `json`, `enum`
    /// or `relation`. Defaults to `string`.
    content_type: Option<String>,
    display_name: Option<String>,
    /// What the field holds, up to 500 characters.
    description: Option<String>,
    /// The allowed values. Required for `enum` fields and only valid for them.
    enum_values: Option<Vec<String>>,
    /// The link to the target resource. Required for `relation` fields and only valid for them.
    relation: Option<Relation>,
}

#[derive(Deserialize, JsonSchema)]
struct UpdateField {
    /// The field id or name.
    field: String,
    /// A new name. Omitted properties keep their current values.
    name: Option<String>,
    /// A new content type. Pass `none` to clear it.
    content_type: Option<String>,
    display_name: Option<String>,
    description: Option<String>,
    enum_values: Option<Vec<String>>,
    relation: Option<Relation>,
}

/// The rules for a field on one resource.
#[derive(Deserialize, JsonSchema)]
struct BindingRules {
    /// The value must be present on create. Defaults to false.
    required: Option<bool>,
    sortable: Option<bool>,
    searchable: Option<bool>,
    /// Values must be unique across the resource's rows.
    unique: Option<bool>,
    /// The value used when a row omits the field. Must suit the field's type and pass its validations.
    default_value: Option<Value>,
    /// An object of rules for the field's type, such as `{"min_length": 3, "email": true}`. Rules that
    /// need no argument take `true`. `fields_view` lists the rules allowed for a field; enum fields
    /// take only `one_of`, an array within the field's enum values.
    validations: Option<Value>,
    /// Fill the field from another field on the same resource:
    /// `{"transform": "slug", "field": "title"}`. Transforms are `slug`, `lowercase`, `uppercase`, `trim`,
    /// `prefix` (needs `prefix`) and `suffix` (needs `suffix`).
    generated_from: Option<Value>,
}

impl BindingRules {
    fn into_binding(self) -> Binding {
        Binding {
            required: self.required.unwrap_or(false),
            sortable: self.sortable.unwrap_or(false),
            searchable: self.searchable.unwrap_or(false),
            unique: self.unique.unwrap_or(false),
            default_value: self.default_value,
            validations: self.validations,
            generated_from: self.generated_from,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct Attachment {
    /// The field id or name.
    field: String,
    /// The resource id or name.
    resource: String,
    #[serde(flatten)]
    rules: BindingRules,
}

#[derive(Deserialize, JsonSchema)]
struct FieldOnResource {
    /// The field id or name.
    field: String,
    /// The resource id or name.
    resource: String,
}

#[tool_router(router = fields_router, vis = "pub(super)")]
impl Charter {
    #[tool(description = "List every field.", annotations(read_only_hint = true))]
    async fn fields_list(&self) -> CallToolResult {
        self.run(async {
            let mut fields = Field::all_live().await?;
            fields.sort_by(|a, b| a.name.cmp(&b.name));

            listing("fields", &fields)
        })
        .await
    }

    #[tool(
        description = "Show a field, the resources it is attached to with its binding rules, and the validation rules its type allows.",
        annotations(read_only_hint = true)
    )]
    async fn fields_view(&self, Parameters(FieldRef { field }): Parameters<FieldRef>) -> CallToolResult {
        self.run(async {
            let field = lookup::field(&field).await?;
            let resources = field.resources().joined().get().await?;

            let allowed = field_validations::allowed_rules(&field.field_type)
                .iter()
                .map(|rule| json!({ "rule": rule.name, "description": rule.hint }))
                .collect::<Vec<_>>();

            Ok(json!({
                "field": to_json(&field)?,
                "resources": to_json(&resources)?,
                "allowed_validation_rules": allowed,
            }))
        })
        .await
    }

    #[tool(
        description = "Create a field. Attach it to a resource with fields_attach.",
        annotations(destructive_hint = false)
    )]
    async fn fields_create(&self, Parameters(input): Parameters<CreateField>) -> CallToolResult {
        self.run(async {
            let field = fields::create(FieldInput {
                name: input.name,
                content_type: input.content_type,
                display_name: input.display_name,
                description: input.description,
                enum_values: input.enum_values.map(|values| json!(values)),
                relations: input.relation.as_ref().map(to_json).transpose()?,
            })
            .await?;

            Ok(json!({ "field": to_json(&field)? }))
        })
        .await
    }

    #[tool(description = "Change a field. Properties you leave out keep their current values.")]
    async fn fields_update(&self, Parameters(input): Parameters<UpdateField>) -> CallToolResult {
        self.run(async {
            let field = lookup::field(&input.field).await?;

            let content_type = match input.content_type {
                Some(content_type) => fields::parse_content_type(Some(content_type))?,
                None => field.content_type.clone(),
            };

            let enum_values = if content_type.as_deref() == Some("enum") {
                input
                    .enum_values
                    .map(|values| json!(values))
                    .or_else(|| field.enum_values.clone())
            } else {
                None
            };

            let relations = if content_type.as_deref() == Some("relation") {
                input
                    .relation
                    .as_ref()
                    .map(to_json)
                    .transpose()?
                    .or_else(|| field.relations.clone())
            } else {
                None
            };

            let updated = fields::update(
                field.id,
                FieldInput {
                    name: input.name.unwrap_or_else(|| field.name.clone()),
                    content_type,
                    display_name: input.display_name.or_else(|| field.display_name.clone()),
                    description: input.description.or_else(|| field.description.clone()),
                    enum_values,
                    relations,
                },
            )
            .await?;

            Ok(json!({ "field": to_json(&updated)? }))
        })
        .await
    }

    #[tool(
        description = "Delete a field and detach it from every resource.",
        annotations(destructive_hint = true)
    )]
    async fn fields_delete(&self, Parameters(FieldRef { field }): Parameters<FieldRef>) -> CallToolResult {
        self.run(async {
            let field = lookup::field(&field).await?;
            let deleted = fields::delete(field.id).await?;

            message(format!("Deleted field `{}`.", deleted.name))
        })
        .await
    }

    #[tool(
        description = "Attach a field to a resource with the rules that apply to it there.",
        annotations(destructive_hint = false)
    )]
    async fn fields_attach(&self, Parameters(input): Parameters<Attachment>) -> CallToolResult {
        self.run(async {
            let field = lookup::field(&input.field).await?;
            let resource = lookup::resource(&input.resource).await?;

            fields::attach(&field, &resource, input.rules.into_binding()).await?;

            message(format!(
                "Attached field `{}` to resource `{}`.",
                field.name, resource.name
            ))
        })
        .await
    }

    #[tool(description = "Replace the rules of a field already attached to a resource. Omitted rules are reset.")]
    async fn fields_update_binding(&self, Parameters(input): Parameters<Attachment>) -> CallToolResult {
        self.run(async {
            let field = lookup::field(&input.field).await?;
            let resource = lookup::resource(&input.resource).await?;

            fields::update_binding(&field, &resource, input.rules.into_binding()).await?;

            message(format!(
                "Updated the rules of field `{}` on resource `{}`.",
                field.name, resource.name
            ))
        })
        .await
    }

    #[tool(
        description = "Detach a field from a resource.",
        annotations(destructive_hint = true)
    )]
    async fn fields_detach(&self, Parameters(input): Parameters<FieldOnResource>) -> CallToolResult {
        self.run(async {
            let field = lookup::field(&input.field).await?;
            let resource = lookup::resource(&input.resource).await?;

            fields::detach(&field, &resource).await?;

            message(format!(
                "Detached field `{}` from resource `{}`.",
                field.name, resource.name
            ))
        })
        .await
    }
}
