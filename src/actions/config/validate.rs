//! Validation for an imported config file. Runs for both dry runs and `--apply` so bad input always fails closed.

use std::collections::{HashMap, HashSet};

use super::document::{BindingEntry, ConfigFile, FieldEntry, PermissionEntry, ResourceEntry, WebhookEntry};
use crate::actions::fields::{self, Binding, BoundField, CONTENT_TYPES, is_valid_content_type};
use crate::actions::resources;
use crate::actions::webhooks;
use crate::models::{Permission, WebhookHeader, validate_role_name};
use crate::support::names;
use crate::support::webhooks as webhook_support;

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
    check_unique(
        config.webhooks.iter().map(|webhook| webhook.name.as_str()),
        "webhook",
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

    for webhook in &config.webhooks {
        check_webhook(webhook, &mut errors);
    }

    if errors.is_empty() {
        return Ok(());
    }

    Err(laravel::Error::msg(format!(
        "invalid config:\n{}",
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

    if !is_valid_content_type(&field.field_type) {
        errors.push(format!(
            "{at}: invalid type `{}`. expected one of: {}",
            field.field_type,
            CONTENT_TYPES.join(", ")
        ));
    }

    fields::check_enum_values(&field.field_type, field.enum_values.as_ref(), &at, errors);
    fields::check_sensitive(&field.field_type, field.sensitive, &at, errors);
    fields::check_relations(
        &field.field_type,
        field.relations.as_ref(),
        |name| known.resources.contains(name),
        &at,
        errors,
    );
}

async fn check_resource(resource: &mut ResourceEntry, known: &Known, errors: &mut Vec<String>) {
    let at = format!("resources.{}", resource.name);

    if let Err(error) = resources::validate_name(&resource.name).await {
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
    let sensitive_siblings = resource
        .fields
        .iter()
        .filter(|binding| known.fields.get(&binding.field).is_some_and(|field| field.sensitive))
        .map(|binding| binding.field.clone())
        .collect::<HashSet<_>>();

    for binding in &mut resource.fields {
        check_binding(
            binding,
            &siblings,
            &sensitive_siblings,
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
    sensitive_siblings: &HashSet<String>,
    known: &Known,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(field) = known.fields.get(&binding.field) else {
        errors.push(format!("{at}: unknown field `{}`", binding.field));
        return;
    };

    let mut checked = Binding {
        required: binding.required,
        sortable: binding.sortable,
        searchable: binding.searchable,
        unique: binding.unique,
        validations: binding.validations.take(),
        default_value: binding.default_value.take(),
        generated_from: binding.generated_from.take(),
        section: binding.section.take(),
        position: binding.position,
    };

    let bound = BoundField {
        name: &binding.field,
        field_type: &field.field_type,
        enum_values: field.enum_values.as_ref(),
        sensitive: field.sensitive,
    };

    fields::check_binding(&bound, &mut checked, siblings, sensitive_siblings, at, errors).await;

    binding.validations = checked.validations;
    binding.default_value = checked.default_value;
    binding.generated_from = checked.generated_from;
    binding.section = checked.section;
    binding.position = checked.position;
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

    refuse_sensitive_rules(permission, known, &at, errors);

    if permission
        .description
        .as_ref()
        .is_some_and(|description| description.len() > 500)
    {
        errors.push(format!("{at}: description cannot exceed 500 characters"));
    }
}

fn refuse_sensitive_rules(permission: &PermissionEntry, known: &Known, at: &str, errors: &mut Vec<String>) {
    let sensitive = known
        .fields
        .values()
        .filter(|field| field.sensitive)
        .map(|field| field.name.as_str())
        .collect::<HashSet<_>>();

    if sensitive.is_empty() {
        return;
    }

    if let Some(filters) = &permission.filters
        && let Ok(parsed) = crate::support::authz::parse_filters(filters)
    {
        for name in filter_fields(&parsed) {
            if sensitive.contains(name.as_str()) {
                errors.push(format!("{at}: filters cannot name sensitive field `{name}`"));
            }
        }
    }

    if let Some(checks) = &permission.checks
        && let Ok(parsed) = crate::support::authz::parse_checks(checks)
    {
        for check in parsed {
            let name = match check {
                crate::support::authz::Check::Eq { field, .. } | crate::support::authz::Check::In { field, .. } => {
                    field
                }
            };
            if sensitive.contains(name.as_str()) {
                errors.push(format!("{at}: checks cannot name sensitive field `{name}`"));
            }
        }
    }
}

fn check_webhook(webhook: &WebhookEntry, errors: &mut Vec<String>) {
    let at = format!("webhooks.{}", webhook.name);

    if let Err(error) = webhooks::validate_name(&webhook.name) {
        errors.push(format!("{at}: {error}"));
    }

    if let Err(error) = webhook_support::validate_url(&webhook.url) {
        errors.push(format!("{at}: {error}"));
    }

    if let Err(error) = webhooks::validate_events(&webhook.events) {
        errors.push(format!("{at}: {error}"));
    }

    if let Some(secret_env) = webhook.secret_env.as_deref()
        && let Err(error) = webhook_support::validate_env_name(secret_env)
    {
        errors.push(format!("{at}: {error}"));
    }

    for header in &webhook.headers {
        let header = WebhookHeader {
            name: header.name.clone(),
            value_env: header.value_env.clone(),
        };
        if let Err(error) = webhook_support::validate_header(&header) {
            errors.push(format!("{at}: {error}"));
        }
    }
}

fn filter_fields(filters: &[crate::support::authz::Filter]) -> Vec<String> {
    let mut names = Vec::new();

    for filter in filters {
        match filter {
            crate::support::authz::Filter::And(children) | crate::support::authz::Filter::Or(children) => {
                names.extend(filter_fields(children));
            }
            crate::support::authz::Filter::Compare { field, .. }
            | crate::support::authz::Filter::In { field, .. }
            | crate::support::authz::Filter::Nin { field, .. }
            | crate::support::authz::Filter::InRef { field, .. }
            | crate::support::authz::Filter::NinRef { field, .. }
            | crate::support::authz::Filter::IsNull { field }
            | crate::support::authz::Filter::IsNotNull { field } => names.push(field.clone()),
        }
    }

    names
}
