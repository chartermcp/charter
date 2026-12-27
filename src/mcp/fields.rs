use std::collections::HashSet;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Charter, listing, lookup, message, to_json};
use crate::actions::fields::{self, Binding, BoundField, FieldInput};
use crate::models::{Field, Resource};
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
struct FieldDefinition {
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
    /// Encrypt stored values and mask them on read. Defaults to false. Relation fields cannot be
    /// sensitive. Charter refuses unique, searchable, and sortable bindings on sensitive fields.
    sensitive: Option<bool>,
}

impl FieldDefinition {
    fn into_input(self) -> laravel::Result<FieldInput> {
        Ok(FieldInput {
            name: self.name,
            content_type: self.content_type,
            display_name: self.display_name,
            description: self.description,
            enum_values: self.enum_values.map(|values| json!(values)),
            relations: self.relation.as_ref().map(to_json).transpose()?,
            sensitive: self.sensitive.unwrap_or(false),
        })
    }
}

#[derive(Deserialize, JsonSchema)]
struct CreateField {
    #[serde(flatten)]
    definition: FieldDefinition,
    /// Attach the new field to this resource, by id or name.
    resource: Option<String>,
    /// Rules for that attachment. Send this together with `resource`.
    binding: Option<BindingRules>,
}

/// A field to create or reuse, with the binding rules for this resource.
#[derive(Deserialize, JsonSchema)]
pub(crate) struct AssignedField {
    #[serde(flatten)]
    definition: FieldDefinition,
    #[serde(flatten)]
    rules: BindingRules,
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
    /// Mark or unmark the field as sensitive. Omitted keeps the current value. Relation fields
    /// cannot be sensitive.
    sensitive: Option<bool>,
}

/// The rules for a field on one resource.
#[derive(Deserialize, JsonSchema, Default)]
struct BindingRules {
    /// The value must be present on create. Defaults to false.
    required: Option<bool>,
    /// Allow sorting by this field. Refused on sensitive fields.
    sortable: Option<bool>,
    /// Allow searching this field. Refused on sensitive fields.
    searchable: Option<bool>,
    /// Values must be unique across the resource's rows. Refused on sensitive fields.
    unique: Option<bool>,
    /// The value used when a row omits the field. Must suit the field's type and pass its validations.
    default_value: Option<Value>,
    /// An object of rules for the field's type, such as `{"min_length": 3, "email": true}`. Rules that
    /// need no argument take `true`. `fields_view` lists the rules allowed for a field; enum fields
    /// take only `one_of`, an array within the field's enum values.
    validations: Option<Value>,
    /// Fill the field from another field on the same resource:
    /// `{"transform": "slug", "field": "title"}`. Transforms are `slug`, `lowercase`, `uppercase`, `trim`,
    /// `prefix` (needs `prefix`) and `suffix` (needs `suffix`). Refused when this field or the source
    /// field is sensitive.
    generated_from: Option<Value>,
    /// Optional editor section/group label for this field on the resource (max 64 characters).
    section: Option<String>,
    /// Optional non-negative display order within the resource's editor layout.
    position: Option<i32>,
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
            section: self.section,
            position: self.position,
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
        description = "Create a field. Pass resource to attach it in this call; fields_attach attaches a field that already exists.",
        annotations(destructive_hint = false)
    )]
    async fn fields_create(&self, Parameters(input): Parameters<CreateField>) -> CallToolResult {
        self.run(Box::pin(async {
            let CreateField {
                definition,
                resource,
                binding,
            } = input;

            if binding.is_some() && resource.is_none() {
                return Err(laravel::Error::msg("binding is only valid together with resource"));
            }

            let mut binding = binding.unwrap_or_default().into_binding();

            if let Some(resource) = resource {
                let resource = lookup::resource(&resource).await?;
                let validated = fields::validate(definition.into_input()?, &[]).await?;
                let siblings = resource
                    .fields()
                    .joined()
                    .get()
                    .await?
                    .into_iter()
                    .map(|field| field.name.clone())
                    .collect::<Vec<_>>();
                let sensitive_siblings = sensitive_among(&siblings, &HashSet::new()).await?;
                ensure_binding(&validated, &mut binding, &siblings, &sensitive_siblings, "binding").await?;

                let field = fields::create(validated).await?;
                fields::attach(&field, &resource, binding).await?;

                return Ok(json!({ "field": to_json(&field)?, "resource": to_json(&resource)? }));
            }

            let field = fields::create(definition.into_input()?).await?;

            Ok(json!({ "field": to_json(&field)? }))
        }))
        .await
    }

    #[tool(description = "Change a field. Properties you leave out keep their current values.")]
    async fn fields_update(&self, Parameters(input): Parameters<UpdateField>) -> CallToolResult {
        self.run(Box::pin(async {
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
                    sensitive: input.sensitive.unwrap_or(field.sensitive),
                },
            )
            .await?;

            Ok(json!({ "field": to_json(&updated)? }))
        }))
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
        description = "Attach an existing field to a resource with the rules that apply to it there.",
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

enum FieldPlan {
    Create(Box<FieldInput>),
    Reuse(Box<Field>),
}

/// A field checked and ready to attach, in an order where generated fields follow their source.
pub(crate) struct PreparedField {
    plan: FieldPlan,
    binding: Binding,
    name: String,
}

enum FieldCheck {
    Ready(Box<PreparedField>),
    Problems(Vec<String>),
}

/// Check field definitions and bindings before any write. Relation targets may name `resource_name`.
pub(crate) async fn prepare_fields(
    resource_name: &str,
    fields: Vec<AssignedField>,
) -> laravel::Result<Vec<PreparedField>> {
    let mut seen = HashSet::with_capacity(fields.len());

    for field in &fields {
        if !seen.insert(field.definition.name.as_str()) {
            return Err(laravel::Error::msg(format!(
                "field `{}` is listed more than once",
                field.definition.name
            )));
        }
    }

    let names = fields
        .iter()
        .map(|field| field.definition.name.clone())
        .collect::<Vec<_>>();
    let pending_sensitive = fields
        .iter()
        .filter(|field| field.definition.sensitive.unwrap_or(false))
        .map(|field| field.definition.name.clone())
        .collect::<HashSet<_>>();
    let sensitive_siblings = sensitive_among(&names, &pending_sensitive).await?;
    let mut prepared = Vec::with_capacity(fields.len());
    let mut problems = Vec::new();

    for field in fields {
        match prepare_one(resource_name, &names, field, &sensitive_siblings).await? {
            FieldCheck::Ready(item) => prepared.push(*item),
            FieldCheck::Problems(found) => problems.extend(found),
        }
    }

    if !problems.is_empty() {
        return Err(laravel::Error::msg(problems.join("; ")));
    }

    in_attach_order(prepared).map_err(laravel::Error::msg)
}

/// Create any missing fields and attach each one to `resource`.
pub(crate) async fn attach_prepared(resource: &Resource, prepared: Vec<PreparedField>) -> laravel::Result<()> {
    for item in prepared {
        let field = match item.plan {
            FieldPlan::Create(input) => fields::create(*input).await?,
            FieldPlan::Reuse(field) => *field,
        };

        fields::attach(&field, resource, item.binding).await?;
    }

    Ok(())
}

async fn prepare_one(
    resource_name: &str,
    names: &[String],
    field: AssignedField,
    sensitive_siblings: &HashSet<String>,
) -> laravel::Result<FieldCheck> {
    let name = field.definition.name.clone();
    let mut binding = field.rules.into_binding();
    let at = format!("fields.{name}");

    let existing = Field::query()
        .filter(Field::deleted_at.is_null() & Field::name.eq(name.as_str()))
        .first()
        .await?;

    let plan = if let Some(existing) = existing {
        if let Err(problem) = agrees_with_existing(&existing, &field.definition) {
            return Ok(FieldCheck::Problems(vec![problem]));
        }

        let mut problems = Vec::new();
        fields::check_binding(
            &BoundField::of(&existing),
            &mut binding,
            names,
            sensitive_siblings,
            &at,
            &mut problems,
        )
        .await;

        if !problems.is_empty() {
            return Ok(FieldCheck::Problems(problems));
        }

        FieldPlan::Reuse(Box::new(existing))
    } else {
        let input = match fields::validate(field.definition.into_input()?, &[resource_name]).await {
            Ok(input) => input,
            Err(error) => return Ok(FieldCheck::Problems(vec![error.to_string()])),
        };

        if let Err(error) = ensure_binding(&input, &mut binding, names, sensitive_siblings, &at).await {
            return Ok(FieldCheck::Problems(vec![error.to_string()]));
        }

        FieldPlan::Create(Box::new(input))
    };

    Ok(FieldCheck::Ready(Box::new(PreparedField { plan, binding, name })))
}

fn agrees_with_existing(existing: &Field, definition: &FieldDefinition) -> Result<(), String> {
    if let Some(content_type) = &definition.content_type {
        let parsed = fields::parse_content_type(Some(content_type.clone())).map_err(|error| error.to_string())?;
        let expected = parsed.unwrap_or_else(|| String::from("string"));

        if existing.field_type != expected {
            return Err(format!(
                "field `{}` already exists as `{}`, not `{expected}`",
                existing.name, existing.field_type
            ));
        }
    }

    if let Some(values) = &definition.enum_values {
        let sent = json!(values);

        if existing.enum_values.as_ref() != Some(&sent) {
            return Err(format!(
                "field `{}` already exists with different enum values",
                existing.name
            ));
        }
    }

    if let Some(relation) = &definition.relation {
        let sent = to_json(relation).map_err(|error| error.to_string())?;

        if existing.relations.as_ref() != Some(&sent) {
            return Err(format!(
                "field `{}` already exists with a different relation",
                existing.name
            ));
        }
    }

    if let Some(sensitive) = definition.sensitive
        && existing.sensitive != sensitive
    {
        return Err(format!(
            "field `{}` already exists as sensitive={}, not {sensitive}",
            existing.name, existing.sensitive
        ));
    }

    Ok(())
}

async fn ensure_binding(
    input: &FieldInput,
    binding: &mut Binding,
    siblings: &[String],
    sensitive_siblings: &HashSet<String>,
    at: &str,
) -> laravel::Result<()> {
    let field_type = input.content_type.as_deref().unwrap_or("string");
    let bound = BoundField {
        name: &input.name,
        field_type,
        enum_values: input.enum_values.as_ref(),
        sensitive: input.sensitive,
    };
    let mut errors = Vec::new();
    fields::check_binding(&bound, binding, siblings, sensitive_siblings, at, &mut errors).await;

    if errors.is_empty() {
        Ok(())
    } else {
        Err(laravel::Error::msg(errors.join("; ")))
    }
}

fn in_attach_order(mut pending: Vec<PreparedField>) -> Result<Vec<PreparedField>, String> {
    let names = pending
        .iter()
        .map(|item| item.name.clone())
        .collect::<HashSet<String>>();
    let mut ordered: Vec<PreparedField> = Vec::with_capacity(pending.len());

    while !pending.is_empty() {
        let ready = pending.iter().position(|item| {
            let Some(source) = generation_source(&item.binding) else {
                return true;
            };

            if !names.contains(source) {
                return true;
            }

            ordered.iter().any(|done: &PreparedField| done.name == source)
        });

        let Some(ready) = ready else {
            let stuck = pending
                .iter()
                .map(|item| format!("`{}`", item.name))
                .collect::<Vec<_>>()
                .join(", ");

            return Err(format!("fields {stuck} depend on each other"));
        };

        ordered.push(pending.remove(ready));
    }

    Ok(ordered)
}

fn generation_source(binding: &Binding) -> Option<&str> {
    binding.generated_from.as_ref()?.as_object()?.get("field")?.as_str()
}

async fn sensitive_among(names: &[String], pending: &HashSet<String>) -> laravel::Result<HashSet<String>> {
    let wanted = names.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut sensitive = pending
        .iter()
        .filter(|name| wanted.contains(name.as_str()))
        .cloned()
        .collect::<HashSet<_>>();

    if names.is_empty() {
        return Ok(sensitive);
    }

    let stored = Field::query()
        .filter(Field::deleted_at.is_null() & Field::sensitive.eq(true) & Field::name.is_in(names))
        .pluck(Field::name)
        .await?;
    sensitive.extend(stored);

    Ok(sensitive)
}
