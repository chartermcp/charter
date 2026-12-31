//! Creating fields and binding them to resources.
//!
//! The `check_*` helpers push every problem they find onto a list so an import can report them all
//! at once; the actions turn that list into a single error.

use std::collections::HashSet;

use laravel::db;
use laravel::model::{JoinValues, create, joined, update};
use laravel::str::Uuid;
use serde_json::{Map, Value};

use crate::actions::resources::optional_description;
use crate::events::{FieldCreated, FieldDeleted, FieldUpdated};
use crate::models::{Field, Resource, ResourceField};
use crate::support::ledger::{self, Link};
use crate::support::relation::Relation;
use crate::support::{field_validations, names, registry, sensitive};

pub const CONTENT_TYPES: &[&str] = &[
    "string",
    "text",
    "number",
    "boolean",
    "datetime",
    "timestamp",
    "uuid",
    "json",
    "enum",
    "relation",
];

pub const RELATION_TYPES: &[&str] = &["many-to-one", "one-to-one", "one-to-many", "many-to-many"];
pub const ON_DELETE: &[&str] = &["cascade", "restrict", "none"];
pub const TRANSFORMS: &[&str] = &["slug", "lowercase", "uppercase", "trim", "prefix", "suffix"];
pub const AUTH_USERS: &str = "auth_users";

pub fn is_valid_content_type(value: &str) -> bool {
    CONTENT_TYPES.contains(&value)
}

/// Read a content type, treating an empty value or `none` as unset.
pub fn parse_content_type(value: Option<String>) -> laravel::Result<Option<String>> {
    match value {
        None => Ok(None),
        Some(value) if value.is_empty() || value == "none" => Ok(None),
        Some(value) if is_valid_content_type(&value) => Ok(Some(value)),
        Some(value) => Err(laravel::Error::msg(format!(
            "invalid content type `{value}`. expected one of: {}",
            CONTENT_TYPES.join(", ")
        ))),
    }
}

/// Everything a field is made of. Updating replaces all of it.
#[derive(Clone, Debug, Default)]
pub struct FieldInput {
    pub name: String,
    pub content_type: Option<String>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub enum_values: Option<Value>,
    pub relations: Option<Value>,
    pub sensitive: bool,
}

/// A partial update. `None` keeps the current value, and an empty string clears it.
#[derive(Clone, Debug, Default)]
pub struct FieldChanges {
    pub name: Option<String>,
    pub content_type: Option<String>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub enum_values: Option<Value>,
    pub relations: Option<Value>,
    pub sensitive: Option<bool>,
}

impl FieldChanges {
    /// Merge these changes into `field`. Kept enum values and relations are dropped when the
    /// resulting type no longer takes them.
    pub fn apply(self, field: &Field) -> laravel::Result<FieldInput> {
        let content_type = match self.content_type {
            Some(content_type) => parse_content_type(Some(content_type))?,
            // An unset content type means `string`, so any other stored type has to be carried over...
            None if field.content_type.is_none() && field.field_type != "string" => Some(field.field_type.clone()),
            None => field.content_type.clone(),
        };
        let kept = |kind: &str, value: &Option<Value>| value.clone().filter(|_| content_type.as_deref() == Some(kind));

        Ok(FieldInput {
            enum_values: self.enum_values.or_else(|| kept("enum", &field.enum_values)),
            relations: self
                .relations
                .or_else(|| kept("relation", &field.relations).map(Relation::normalize)),
            name: self.name.unwrap_or_else(|| field.name.clone()),
            content_type,
            display_name: self.display_name.or_else(|| field.display_name.clone()),
            description: self.description.or_else(|| field.description.clone()),
            sensitive: self.sensitive.unwrap_or(field.sensitive),
        })
    }
}

pub async fn create(input: FieldInput) -> laravel::Result<Field> {
    let input = checked(input, None, &[]).await?;
    let field_type = input.content_type.clone().unwrap_or_else(|| String::from("string"));

    let field = create!(Field {
        name: input.name,
        field_type,
        display_name: input.display_name,
        description: input.description,
        content_type: input.content_type,
        enum_values: input.enum_values,
        relations: input.relations,
        sensitive: input.sensitive,
    })
    .await?;

    FieldCreated { field: field.clone() }.dispatch().await?;

    Ok(field)
}

pub async fn update(id: Uuid, input: FieldInput) -> laravel::Result<Field> {
    let field = Field::find_live_or_fail(id).await?;
    replace(field, input).await
}

pub async fn patch(id: Uuid, changes: FieldChanges) -> laravel::Result<Field> {
    let field = Field::find_live_or_fail(id).await?;
    let input = changes.apply(&field)?;
    replace(field, input).await
}

async fn replace(field: Field, input: FieldInput) -> laravel::Result<Field> {
    let id = field.id;
    let input = checked(input, Some(id), &[]).await?;
    let field_type = input.content_type.clone().unwrap_or_else(|| String::from("string"));

    if input.sensitive {
        refuse_sensitive_bindings(&field).await?;
    }

    let field = Box::pin(db::transaction(async |_| {
        // Locking serializes concurrent flips of `sensitive`, which would otherwise rewrite twice...
        let mut field = Field::query()
            .filter(Field::deleted_at.is_null() & Field::id.eq(id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let was_sensitive = field.sensitive;

        update!(field {
            name: input.name,
            field_type: field_type,
            display_name: input.display_name,
            description: input.description,
            content_type: input.content_type,
            enum_values: input.enum_values,
            relations: input.relations,
            sensitive: input.sensitive,
        })
        .await?;

        sensitive::rewrite_stored(&field, was_sensitive).await?;

        Ok(field)
    }))
    .await?;

    FieldUpdated { field: field.clone() }.dispatch().await?;

    Ok(field)
}

pub async fn delete(id: Uuid) -> laravel::Result<Field> {
    let mut field = Field::find_live_or_fail(id).await?;

    field.detach_all().await?;
    field.soft_delete().await?;

    FieldDeleted { field: field.clone() }.dispatch().await?;

    Ok(field)
}

/// Check a new field the way [`create`] does, without writing it.
///
/// `also_known` names resources that count as relation targets even though they are not stored yet.
pub async fn validate(input: FieldInput, also_known: &[&str]) -> laravel::Result<FieldInput> {
    checked(input, None, also_known).await
}

async fn checked(mut input: FieldInput, except: Option<Uuid>, also_known: &[&str]) -> laravel::Result<FieldInput> {
    names::validate_identifier(&input.name).map_err(laravel::Error::msg)?;

    let taken = Field::query()
        .filter(Field::deleted_at.is_null() & Field::name.eq(input.name.as_str()))
        .first()
        .await?
        .is_some_and(|field| Some(field.id) != except);

    if taken {
        return Err(laravel::Error::msg(format!(
            "a field named `{}` already exists",
            input.name
        )));
    }

    input.content_type = parse_content_type(input.content_type)?;
    input.display_name = input.display_name.filter(|name| !name.is_empty());
    input.description = optional_description(input.description)?;

    let field_type = input.content_type.as_deref().unwrap_or("string");
    let at = format!("fields.{}", input.name);
    let mut errors = Vec::new();

    check_enum_values(field_type, input.enum_values.as_ref(), &at, &mut errors);
    check_sensitive(field_type, input.sensitive, &at, &mut errors);

    let resources = Resource::all_live()
        .await?
        .into_iter()
        .map(|resource| resource.name)
        .collect::<HashSet<_>>();
    check_relations(
        field_type,
        input.relations.as_ref(),
        |name| resources.contains(name) || also_known.contains(&name),
        &at,
        &mut errors,
    );

    into_result(errors)?;

    Ok(input)
}

/// The per-resource rules of a field, once bound to a resource.
#[derive(Clone, Debug, Default)]
pub struct Binding {
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub unique: bool,
    pub default_value: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub section: Option<String>,
    pub position: Option<i32>,
}

impl Binding {
    pub fn rule_count(&self) -> usize {
        self.validations
            .as_ref()
            .and_then(Value::as_object)
            .map_or(0, serde_json::Map::len)
    }

    fn columns(self) -> JoinValues<ResourceField> {
        joined!(ResourceField {
            required: self.required,
            sortable: self.sortable,
            searchable: self.searchable,
            unique: self.unique,
            default_value: self.default_value,
            validations: self.validations,
            generated_from: self.generated_from,
            section: self.section,
            position: self.position,
        })
    }
}

pub async fn attach(field: &Field, resource: &Resource, binding: Binding) -> laravel::Result<()> {
    if is_attached(field, resource).await? {
        return Err(laravel::Error::msg(format!(
            "field `{}` is already attached to resource `{}`",
            field.name, resource.name
        )));
    }

    let binding = checked_binding(field, resource, binding).await?;

    field.resources().attach((resource, binding.columns())).await?;
    registry::invalidate().await?;

    ledger::record_link(Link::Attached, field, resource).await
}

pub async fn update_binding(field: &Field, resource: &Resource, binding: Binding) -> laravel::Result<()> {
    if !is_attached(field, resource).await? {
        return Err(not_attached(field, resource));
    }

    let binding = checked_binding(field, resource, binding).await?;

    field.resources().update_join_row(resource, binding.columns()).await?;
    registry::invalidate().await?;

    ledger::record_link(Link::BindingUpdated, field, resource).await
}

pub async fn detach(field: &Field, resource: &Resource) -> laravel::Result<()> {
    if !is_attached(field, resource).await? {
        return Err(not_attached(field, resource));
    }

    field.detach_from(resource).await
}

async fn is_attached(field: &Field, resource: &Resource) -> laravel::Result<bool> {
    Ok(field.resources().joined().find(resource.id).await?.is_some())
}

fn not_attached(field: &Field, resource: &Resource) -> laravel::Error {
    laravel::Error::msg(format!(
        "field `{}` is not attached to resource `{}`",
        field.name, resource.name
    ))
}

async fn checked_binding(field: &Field, resource: &Resource, mut binding: Binding) -> laravel::Result<Binding> {
    let bound = resource.bound_fields().await?;
    let siblings = bound.iter().map(|sibling| sibling.name.clone()).collect::<Vec<_>>();
    let sensitive_siblings = bound
        .iter()
        .filter(|sibling| sibling.sensitive)
        .map(|sibling| sibling.name.clone())
        .collect::<HashSet<_>>();

    let mut errors = Vec::new();

    check_binding(
        &BoundField::of(field),
        &mut binding,
        &siblings,
        &sensitive_siblings,
        "binding",
        &mut errors,
    )
    .await;

    into_result(errors)?;

    Ok(binding)
}

fn into_result(errors: Vec<String>) -> laravel::Result<()> {
    if errors.is_empty() {
        return Ok(());
    }

    Err(laravel::Error::msg(errors.join("; ")))
}

/// What a binding is checked against.
pub struct BoundField<'a> {
    pub name: &'a str,
    pub field_type: &'a str,
    pub enum_values: Option<&'a Value>,
    pub sensitive: bool,
}

impl<'a> BoundField<'a> {
    pub fn of(field: &'a Field) -> Self {
        Self {
            name: &field.name,
            field_type: &field.field_type,
            enum_values: field.enum_values.as_ref(),
            sensitive: field.sensitive,
        }
    }
}

pub fn check_sensitive(field_type: &str, sensitive: bool, at: &str, errors: &mut Vec<String>) {
    if sensitive && field_type == "relation" {
        errors.push(format!("{at}: relation fields cannot be sensitive"));
    }
}

pub(crate) async fn refuse_sensitive_bindings(field: &Field) -> laravel::Result<()> {
    let resources = field.resources().joined().get().await?;
    let mut errors = Vec::new();

    for resource in resources {
        if resource.join.unique {
            errors.push(format!(
                "field `{}` cannot be sensitive while unique on `{}`",
                field.name, resource.name
            ));
        }
        if resource.join.searchable {
            errors.push(format!(
                "field `{}` cannot be sensitive while searchable on `{}`",
                field.name, resource.name
            ));
        }
        if resource.join.sortable {
            errors.push(format!(
                "field `{}` cannot be sensitive while sortable on `{}`",
                field.name, resource.name
            ));
        }
        if resource.join.generated_from.is_some() {
            errors.push(format!(
                "field `{}` cannot be sensitive while generatedFrom is set on `{}`",
                field.name, resource.name
            ));
        }

        for sibling in resource.fields().joined().get().await? {
            let Some(generated) = sibling.join.generated_from.as_ref() else {
                continue;
            };
            if generated.get("field").and_then(Value::as_str) == Some(field.name.as_str()) {
                errors.push(format!(
                    "field `{}` cannot be sensitive while `{}` on `{}` is generated from it",
                    field.name, sibling.name, resource.name
                ));
            }
        }
    }

    into_result(errors)
}

pub fn check_enum_values(field_type: &str, enum_values: Option<&Value>, at: &str, errors: &mut Vec<String>) {
    match (field_type, enum_values) {
        ("enum", None) => errors.push(format!("{at}: enum fields require `enumValues`")),
        ("enum", Some(values)) => {
            let valid = values
                .as_array()
                .is_some_and(|values| !values.is_empty() && values.iter().all(Value::is_string));
            if !valid {
                errors.push(format!("{at}: `enumValues` must be a non-empty array of strings"));
            }
        }
        (_, Some(_)) => errors.push(format!("{at}: `enumValues` is only valid for enum fields")),
        _ => {}
    }
}

pub fn check_relations(
    field_type: &str,
    relations: Option<&Value>,
    is_known_resource: impl Fn(&str) -> bool,
    at: &str,
    errors: &mut Vec<String>,
) {
    let is_relation = field_type == "relation";

    let Some(relations) = relations else {
        if is_relation {
            errors.push(format!("{at}: relation fields require `relations`"));
        }
        return;
    };

    if !is_relation {
        errors.push(format!("{at}: `relations` is only valid for relation fields"));
        return;
    }

    let Some(object) = relations.as_object() else {
        errors.push(format!("{at}: `relations` must be a table"));
        return;
    };

    for key in object.keys() {
        if !["resource", "type", "name", "onDelete"].contains(&key.as_str()) {
            errors.push(format!("{at}: unknown `relations` key `{key}`"));
        }
    }

    match object.get("resource").and_then(Value::as_str) {
        Some(target) if target == AUTH_USERS || is_known_resource(target) => {}
        Some(target) => errors.push(format!("{at}: relation targets unknown resource `{target}`")),
        None => errors.push(format!("{at}: `relations.resource` is required")),
    }

    check_choice(object, "type", RELATION_TYPES, true, at, errors);
    check_choice(object, "onDelete", ON_DELETE, false, at, errors);

    if let Some(name) = object.get("name") {
        match name.as_str() {
            Some(name) => {
                if let Err(error) = names::validate_identifier(name) {
                    errors.push(format!("{at}: `relations.name`: {error}"));
                }
            }
            None => errors.push(format!("{at}: `relations.name` must be a string")),
        }
    }
}

fn check_choice(
    object: &Map<String, Value>,
    key: &str,
    allowed: &[&str],
    required: bool,
    at: &str,
    errors: &mut Vec<String>,
) {
    match object.get(key) {
        Some(value) if value.as_str().is_some_and(|value| allowed.contains(&value)) => {}
        Some(_) => errors.push(format!(
            "{at}: `relations.{key}` must be one of: {}",
            allowed.join(", ")
        )),
        None if required => errors.push(format!("{at}: `relations.{key}` is required")),
        None => {}
    }
}

/// Check a binding against its field, normalizing the validations in place.
pub async fn check_binding(
    field: &BoundField<'_>,
    binding: &mut Binding,
    siblings: &[String],
    sensitive_siblings: &HashSet<String>,
    at: &str,
    errors: &mut Vec<String>,
) {
    if field.sensitive {
        if binding.unique {
            errors.push(format!("{at}: unique is not allowed on a sensitive field"));
        }
        if binding.searchable {
            errors.push(format!("{at}: searchable is not allowed on a sensitive field"));
        }
        if binding.sortable {
            errors.push(format!("{at}: sortable is not allowed on a sensitive field"));
        }
        if binding.generated_from.is_some() {
            errors.push(format!("{at}: generatedFrom cannot fill a sensitive field"));
        }
    }
    if let Some(validations) = &binding.validations {
        let parsed = if field.field_type == "enum" {
            parse_enum_validations(validations, field.enum_values)
        } else {
            field_validations::parse_validations(field.field_type, validations)
        };

        match parsed {
            Ok(parsed) => binding.validations = Some(Value::Object(parsed)),
            Err(error) => errors.push(format!("{at}: validations: {error}")),
        }
    }

    if let Some(default) = &binding.default_value {
        if let Err(error) = field_validations::type_check_default(field.field_type, default) {
            errors.push(format!("{at}: defaultValue: {error}"));
        } else if let Some(Value::Object(rules)) = &binding.validations
            && let Err(error) = field_validations::validate_value(field.name, default, rules).await
        {
            errors.push(format!("{at}: defaultValue: {error}"));
        }
    }

    if let Some(generated) = &binding.generated_from {
        check_generated_from(generated, field.name, siblings, sensitive_siblings, at, errors);
    }

    binding.section = binding
        .section
        .take()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    if let Some(section) = &binding.section
        && section.chars().count() > 64
    {
        errors.push(format!("{at}: section cannot exceed 64 characters"));
    }

    if let Some(position) = binding.position
        && position < 0
    {
        errors.push(format!("{at}: position must be 0 or greater"));
    }
}

/// Enum bindings take a single `one_of` rule, which must stay within `enumValues`.
fn parse_enum_validations(validations: &Value, enum_values: Option<&Value>) -> Result<Map<String, Value>, String> {
    let object = validations
        .as_object()
        .ok_or_else(|| String::from("Validations must be a table"))?;

    if let Some(rule) = object.keys().find(|rule| rule.as_str() != "one_of") {
        return Err(format!("Rule `{rule}` is not allowed for field type `enum`"));
    }

    let allowed = enum_values.and_then(Value::as_array).map_or_default(Vec::as_slice);

    let values = object
        .get("one_of")
        .and_then(Value::as_array)
        .filter(|values| !values.is_empty() && values.iter().all(Value::is_string))
        .ok_or_else(|| String::from("Rule `one_of` expects a non-empty array of strings"))?;

    if let Some(value) = values.iter().find(|value| !allowed.contains(value)) {
        return Err(format!("Rule `one_of` value {value} is not in `enumValues`"));
    }

    Ok(object.clone())
}

pub fn check_generated_from(
    generated: &Value,
    own_field: &str,
    siblings: &[String],
    sensitive_siblings: &HashSet<String>,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(object) = generated.as_object() else {
        errors.push(format!("{at}: generatedFrom must be a table"));
        return;
    };

    for key in object.keys() {
        if !["transform", "field", "prefix", "suffix"].contains(&key.as_str()) {
            errors.push(format!("{at}: unknown generatedFrom key `{key}`"));
        }
    }

    match object.get("field").and_then(Value::as_str) {
        Some(source) if source != own_field && siblings.iter().any(|sibling| sibling == source) => {
            if sensitive_siblings.contains(source) {
                errors.push(format!("{at}: generatedFrom cannot use sensitive field `{source}`"));
            }
        }
        Some(source) => errors.push(format!(
            "{at}: generatedFrom field `{source}` must be another field on the same resource"
        )),
        None => errors.push(format!("{at}: generatedFrom.field is required")),
    }

    let transform = object.get("transform").and_then(Value::as_str);

    match transform {
        Some(transform) if TRANSFORMS.contains(&transform) => {}
        _ => errors.push(format!(
            "{at}: generatedFrom.transform must be one of: {}",
            TRANSFORMS.join(", ")
        )),
    }

    for argument in ["prefix", "suffix"] {
        if transform == Some(argument) && !object.get(argument).is_some_and(Value::is_string) {
            errors.push(format!(
                "{at}: generatedFrom.{argument} is required for the {argument} transform"
            ));
        }
    }
}
