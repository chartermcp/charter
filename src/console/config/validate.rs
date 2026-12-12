//! Validation for an imported config file. Runs for both dry runs and `--apply` so bad input always fails closed.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::document::{BindingEntry, ConfigFile, FieldEntry, PermissionEntry, ResourceEntry};
use crate::console::fields::content_type::{CONTENT_TYPES, is_valid};
use crate::models::{Permission, validate_role_name};
use crate::support::{field_validations, names};

const RELATION_TYPES: &[&str] = &["many-to-one", "one-to-one", "one-to-many", "many-to-many"];
const ON_DELETE: &[&str] = &["cascade", "restrict", "none"];
const TRANSFORMS: &[&str] = &["slug", "lowercase", "uppercase", "trim", "prefix", "suffix"];
const AUTH_USERS: &str = "auth_users";

/// Names a reference in the file may point at.
///
/// Rows only in the database still exist after a plain import, but not after `--prune`.
struct Known {
    resources: HashSet<String>,
    fields: HashMap<String, FieldEntry>,
}

impl Known {
    fn new(config: &ConfigFile, current: &ConfigFile, prune: bool) -> Self {
        let mut resources = config
            .resources
            .iter()
            .map(|resource| resource.name.clone())
            .collect::<HashSet<_>>();
        let mut fields = HashMap::new();

        if !prune {
            resources.extend(current.resources.iter().map(|resource| resource.name.clone()));
            fields.extend(current.fields.iter().map(|field| (field.name.clone(), field.clone())));
        }

        fields.extend(config.fields.iter().map(|field| (field.name.clone(), field.clone())));

        Self { resources, fields }
    }
}

/// Check the whole file, normalizing binding validations in place. Every problem is reported, not just the first.
pub async fn validate(config: &mut ConfigFile, current: &ConfigFile, prune: bool) -> laravel::Result<()> {
    let known = Known::new(config, current, prune);
    let mut errors = Vec::new();

    check_unique(
        config.resources.iter().map(|resource| resource.name.as_str()),
        "resource",
        &mut errors,
    );
    check_unique(
        config.fields.iter().map(|field| field.name.as_str()),
        "field",
        &mut errors,
    );

    for field in &config.fields {
        check_field(field, &known, &mut errors);
    }

    for resource in &mut config.resources {
        check_resource(resource, &known, &mut errors).await;
    }

    for permission in &config.permissions {
        check_permission(permission, &known, &mut errors);
    }

    if errors.is_empty() {
        return Ok(());
    }

    Err(laravel::Error::msg(format!(
        "Invalid config:\n{}",
        errors
            .iter()
            .map(|error| format!("  - {error}"))
            .collect::<Vec<_>>()
            .join("\n")
    )))
}

fn check_unique<'a>(names: impl Iterator<Item = &'a str>, kind: &str, errors: &mut Vec<String>) {
    let mut seen = HashSet::new();

    for name in names {
        if !seen.insert(name) {
            errors.push(format!("{kind} `{name}` is declared more than once"));
        }
    }
}

fn check_field(field: &FieldEntry, known: &Known, errors: &mut Vec<String>) {
    let at = format!("fields.{}", field.name);

    if let Err(error) = names::validate_identifier(&field.name) {
        errors.push(format!("{at}: {error}"));
    }

    if !is_valid(&field.field_type) {
        errors.push(format!(
            "{at}: invalid type `{}`. expected one of: {}",
            field.field_type,
            CONTENT_TYPES.join(", ")
        ));
    }

    check_enum_values(field, &at, errors);
    check_relations(field, known, &at, errors);
}

fn check_enum_values(field: &FieldEntry, at: &str, errors: &mut Vec<String>) {
    match (field.field_type.as_str(), &field.enum_values) {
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

fn check_relations(field: &FieldEntry, known: &Known, at: &str, errors: &mut Vec<String>) {
    let (is_relation, relations) = (field.field_type == "relation", &field.relations);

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
        Some(target) if target == AUTH_USERS || known.resources.contains(target) => {}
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

async fn check_resource(resource: &mut ResourceEntry, known: &Known, errors: &mut Vec<String>) {
    let at = format!("resources.{}", resource.name);

    if let Err(error) = names::validate_identifier(&resource.name) {
        errors.push(format!("{at}: {error}"));
    }

    if resource
        .description
        .as_ref()
        .is_some_and(|description| description.len() > 500)
    {
        errors.push(format!("{at}: description cannot exceed 500 characters"));
    }

    check_unique(
        resource.fields.iter().map(|binding| binding.field.as_str()),
        &format!("{at} field"),
        errors,
    );

    let siblings = resource
        .fields
        .iter()
        .map(|binding| binding.field.clone())
        .collect::<Vec<_>>();

    for binding in &mut resource.fields {
        check_binding(
            binding,
            &siblings,
            known,
            &format!("{at}.fields.{}", binding.field),
            errors,
        )
        .await;
    }
}

async fn check_binding(
    binding: &mut BindingEntry,
    siblings: &[String],
    known: &Known,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(field) = known.fields.get(&binding.field) else {
        errors.push(format!("{at}: unknown field `{}`", binding.field));
        return;
    };
    let field_type = field.field_type.as_str();

    if let Some(validations) = &binding.validations {
        let parsed = if field_type == "enum" {
            parse_enum_validations(validations, field)
        } else {
            field_validations::parse_validations(field_type, validations)
        };

        match parsed {
            Ok(parsed) => binding.validations = Some(Value::Object(parsed)),
            Err(error) => errors.push(format!("{at}: validations: {error}")),
        }
    }

    if let Some(default) = &binding.default_value {
        if let Err(error) = field_validations::type_check_default(field_type, default) {
            errors.push(format!("{at}: defaultValue: {error}"));
        } else if let Some(Value::Object(rules)) = &binding.validations
            && let Err(error) = field_validations::validate_value(&binding.field, default, rules).await
        {
            errors.push(format!("{at}: defaultValue: {error}"));
        }
    }

    if let Some(generated) = &binding.generated_from {
        check_generated_from(generated, &binding.field, siblings, at, errors);
    }
}

/// Enum bindings take a single `one_of` rule, which `fields:attach` offers and which must stay within `enumValues`.
fn parse_enum_validations(validations: &Value, field: &FieldEntry) -> Result<Map<String, Value>, String> {
    let object = validations
        .as_object()
        .ok_or_else(|| String::from("Validations must be a table"))?;

    if let Some(rule) = object.keys().find(|rule| rule.as_str() != "one_of") {
        return Err(format!("Rule `{rule}` is not allowed for field type `enum`"));
    }

    let allowed = field
        .enum_values
        .as_ref()
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();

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

fn check_generated_from(generated: &Value, own_field: &str, siblings: &[String], at: &str, errors: &mut Vec<String>) {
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
        Some(source) if source != own_field && siblings.iter().any(|sibling| sibling == source) => {}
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

fn check_permission(permission: &PermissionEntry, known: &Known, errors: &mut Vec<String>) {
    let at = format!(
        "permissions.{}/{}/{}",
        permission.resource_name, permission.role, permission.action
    );

    if let Err(error) = validate_role_name(&permission.role) {
        errors.push(format!("{at}: role: {error}"));
    }

    if !known.resources.contains(&permission.resource_name) {
        errors.push(format!("{at}: unknown resource `{}`", permission.resource_name));
    }

    if let Err(error) = Permission::validate_payload(
        &permission.fields_json(),
        permission.filters.as_ref(),
        permission.checks.as_ref(),
    ) {
        errors.push(format!("{at}: {error}"));
    }

    if permission
        .description
        .as_ref()
        .is_some_and(|description| description.len() > 500)
    {
        errors.push(format!("{at}: description cannot exceed 500 characters"));
    }
}
