//! Imports `full.toml`, which uses every config option, and checks that each option reached the database.

use std::collections::{BTreeSet, HashSet};

use app::models::{Field, Permission, Resource, Role};
use app::support::authz::Action;
use app::support::field_validations::allowed_rules;
use laravel::event;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use super::{FULL, TempConfig};

const CONTENT_TYPES: [&str; 10] = [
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

fn sections() -> toml::Table {
    toml::from_str(FULL).expect("full.toml should parse")
}

fn section_len(name: &str) -> usize {
    sections()[name].as_array().expect("section is an array").len()
}

/// Every filter atom in a permission, with `_or` groups flattened alongside their children.
fn filter_atoms(filters: &Value, atoms: &mut Vec<Value>) {
    for filter in filters.as_array().expect("filters are an array") {
        atoms.push(filter.clone());
        if let Some(children) = filter.get("filters") {
            filter_atoms(children, atoms);
        }
    }
}

fn operator(atom: &Value) -> &str {
    atom.get("operator").and_then(Value::as_str).unwrap_or("eq")
}

struct Imported {
    fields: Vec<Field>,
    resources: Vec<Resource>,
    /// `(resource, field, binding)` for every attached field.
    bindings: Vec<(String, String, app::models::ResourceField)>,
    permissions: Vec<Permission>,
}

async fn import_full(app: &Application) -> laravel::Result<Imported> {
    let config = TempConfig::with(FULL);
    app.command(&config.import("--apply")).await.assert_successful();

    let resources = Resource::all_live().await?;
    let mut bindings = Vec::new();
    for resource in &resources {
        for bound in resource.fields().joined().get().await? {
            bindings.push((resource.name.clone(), bound.name.clone(), bound.join.clone()));
        }
    }

    Ok(Imported {
        fields: Field::all_live().await?,
        resources,
        bindings,
        permissions: Permission::query().get().await?,
    })
}

#[laravel::test]
async fn every_section_entry_is_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let imported = import_full(&app).await?;

    assert_eq!(imported.fields.len(), section_len("fields"));
    assert_eq!(imported.resources.len(), section_len("resources"));
    assert_eq!(imported.permissions.len(), section_len("permissions"));

    let declared_bindings: usize = sections()["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|resource| {
            resource
                .get("fields")
                .and_then(|fields| fields.as_array())
                .map_or(0, Vec::len)
        })
        .sum();
    assert_eq!(imported.bindings.len(), declared_bindings);

    let roles = Role::all_live()
        .await?
        .into_iter()
        .map(|role| role.name)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        roles.iter().map(String::as_str).collect::<Vec<_>>(),
        ["admin", "anonymous", "editor", "user", "viewer"]
    );

    Ok(())
}

#[laravel::test]
async fn every_field_type_is_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let imported = import_full(&app).await?;

    let types = imported
        .fields
        .iter()
        .map(|field| field.field_type.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(types, CONTENT_TYPES.into_iter().collect::<BTreeSet<_>>());

    let title = Field::find_live_by_name_or_fail("title").await?;
    assert_eq!(title.display_name.as_deref(), Some("Title"));
    assert_eq!(title.description.as_deref(), Some("Headline shown in lists"));
    assert_eq!(title.content_type.as_deref(), Some("string"));
    assert!(!title.sensitive);

    let api_key = Field::find_live_by_name_or_fail("api_key").await?;
    assert!(api_key.sensitive);
    assert_eq!(api_key.display_name.as_deref(), Some("API key"));
    assert_eq!(api_key.content_type.as_deref(), Some("string"));

    let status = Field::find_live_by_name_or_fail("status").await?;
    assert_eq!(
        status.enum_values,
        Some(json!(["draft", "review", "published", "archived"]))
    );

    Ok(())
}

#[laravel::test]
async fn every_relation_type_and_on_delete_is_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let imported = import_full(&app).await?;

    let relations = imported
        .fields
        .iter()
        .filter_map(|field| field.relations.as_ref())
        .collect::<Vec<_>>();

    let types = relations
        .iter()
        .filter_map(|relation| relation["type"].as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        types,
        BTreeSet::from(["many-to-many", "many-to-one", "one-to-many", "one-to-one"])
    );

    let on_delete = relations
        .iter()
        .filter_map(|relation| relation.get("onDelete").and_then(Value::as_str))
        .collect::<BTreeSet<_>>();
    assert_eq!(on_delete, BTreeSet::from(["cascade", "none", "restrict"]));
    assert!(
        relations.iter().any(|relation| relation.get("onDelete").is_none()),
        "omitting onDelete is preserved"
    );

    let targets = relations
        .iter()
        .filter_map(|relation| relation["resource"].as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        targets,
        BTreeSet::from(["auth_users", "categories", "comments", "profiles", "tags"])
    );

    Ok(())
}

#[laravel::test]
async fn resource_flags_are_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    import_full(&app).await?;

    let articles = Resource::find_live_by_name_or_fail("articles").await?;
    assert!(articles.enabled && !articles.read_only && !articles.allow_anonymous_access);
    assert_eq!(articles.description.as_deref(), Some("Blog articles"));

    let pages = Resource::find_live_by_name_or_fail("pages").await?;
    assert!(!pages.enabled && pages.read_only && pages.allow_anonymous_access);

    let contacts = Resource::find_live_by_name_or_fail("contacts").await?;
    assert!(contacts.enabled, "enabled defaults to true when omitted");
    assert!(!contacts.read_only && !contacts.allow_anonymous_access);

    let categories = Resource::find_live_by_name_or_fail("categories").await?;
    assert_eq!(categories.description, None);

    Ok(())
}

#[laravel::test]
async fn every_binding_option_is_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let imported = import_full(&app).await?;

    let binding = |resource: &str, field: &str| {
        imported
            .bindings
            .iter()
            .find(|(candidate, name, _)| candidate == resource && name == field)
            .map(|(_, _, binding)| binding.clone())
            .unwrap_or_else(|| panic!("{resource}.{field} should be bound"))
    };

    let title = binding("articles", "title");
    assert!(title.required && title.sortable && title.searchable && !title.unique);
    assert_eq!(title.validations, Some(json!({ "min_length": 3, "max_length": 200 })));
    assert_eq!(title.default_value, None);
    assert_eq!(title.generated_from, None);

    assert!(binding("articles", "slug").unique);
    let api_key = binding("articles", "api_key");
    assert!(!api_key.unique && !api_key.searchable && !api_key.sortable);
    assert!(!binding("pages", "title").required, "bindings are per resource");
    assert_eq!(binding("pages", "published").default_value, Some(json!(true)));
    assert_eq!(binding("articles", "published").default_value, Some(json!(false)));

    assert_eq!(binding("articles", "quantity").default_value, Some(json!(1)));
    assert_eq!(binding("articles", "weight").default_value, Some(json!(1.5)));
    assert_eq!(
        binding("articles", "created_epoch").default_value,
        Some(json!(1700000000))
    );
    assert_eq!(binding("articles", "status").default_value, Some(json!("draft")));
    assert_eq!(
        binding("articles", "settings").default_value,
        Some(json!({
            "theme": "dark",
            "retries": 3,
            "ratio": 2.0,
            "tags": ["a", "b"],
            "nested": { "enabled": true },
        }))
    );
    assert_eq!(
        binding("articles", "status").validations,
        Some(json!({ "one_of": ["draft", "review", "published"] }))
    );
    assert_eq!(
        binding("articles", "rating").validations,
        Some(json!({ "between": [1, 5.5] }))
    );
    assert_eq!(
        binding("articles", "step").validations,
        Some(json!({ "multiple_of": 0.5 }))
    );

    for flag in ["required", "sortable", "searchable", "unique"] {
        let any = imported.bindings.iter().any(|(_, _, binding)| match flag {
            "required" => binding.required,
            "sortable" => binding.sortable,
            "searchable" => binding.searchable,
            _ => binding.unique,
        });
        assert!(any, "some binding sets {flag}");
    }

    Ok(())
}

#[laravel::test]
async fn every_validation_rule_is_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let imported = import_full(&app).await?;

    let stored = imported
        .bindings
        .iter()
        .filter_map(|(_, _, binding)| binding.validations.as_ref())
        .flat_map(|validations| validations.as_object().unwrap().keys().cloned())
        .collect::<BTreeSet<_>>();

    let mut expected = CONTENT_TYPES
        .iter()
        .flat_map(|field_type| allowed_rules(field_type))
        .map(|rule| rule.name.to_string())
        .collect::<BTreeSet<_>>();
    expected.insert("one_of".to_string());

    let missing = expected.difference(&stored).collect::<Vec<_>>();
    assert!(missing.is_empty(), "full.toml never uses these rules: {missing:?}");

    Ok(())
}

#[laravel::test]
async fn every_generated_from_transform_is_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let imported = import_full(&app).await?;

    let generated = imported
        .bindings
        .iter()
        .filter_map(|(_, _, binding)| binding.generated_from.as_ref())
        .collect::<Vec<_>>();

    let transforms = generated
        .iter()
        .filter_map(|generated| generated["transform"].as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        transforms,
        BTreeSet::from(["lowercase", "prefix", "slug", "suffix", "trim", "uppercase"])
    );

    assert!(generated.contains(&&json!({ "transform": "prefix", "field": "title", "prefix": "ART-" })));
    assert!(generated.contains(&&json!({ "transform": "suffix", "field": "title", "suffix": "-v1" })));

    Ok(())
}

#[laravel::test]
async fn every_permission_action_filter_and_check_is_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let imported = import_full(&app).await?;

    let actions = imported
        .permissions
        .iter()
        .map(|permission| permission.action)
        .collect::<HashSet<_>>();
    assert_eq!(actions, Action::all().into_iter().collect::<HashSet<_>>());

    let mut filters = Vec::new();
    let mut checks = Vec::new();
    for permission in &imported.permissions {
        if let Some(value) = &permission.filters {
            filter_atoms(value, &mut filters);
        }
        if let Some(value) = &permission.checks {
            filter_atoms(value, &mut checks);
        }
    }

    let filter_operators = filters.iter().map(operator).collect::<BTreeSet<_>>();
    assert_eq!(
        filter_operators,
        BTreeSet::from([
            "_or",
            "eq",
            "gt",
            "gte",
            "in",
            "is_not_null",
            "is_null",
            "lt",
            "lte",
            "neq",
            "nin"
        ])
    );

    let ref_table_operators = filters
        .iter()
        .filter(|atom| atom.get("refTable").is_some())
        .map(operator)
        .collect::<BTreeSet<_>>();
    assert_eq!(ref_table_operators, BTreeSet::from(["in", "nin"]));

    assert!(
        filters
            .iter()
            .any(|atom| atom.get("claim").is_some() && operator(atom) == "eq"),
        "eq against a claim"
    );
    assert!(
        filters
            .iter()
            .any(|atom| atom.get("value").is_some() && operator(atom) == "eq"),
        "eq against a value"
    );
    assert!(
        filters.iter().any(|atom| atom.get("operator").is_none()),
        "eq as the default operator"
    );
    assert!(
        filters.iter().any(|atom| atom.get("values").is_some()),
        "in with `values`"
    );
    assert!(
        filters
            .iter()
            .any(|atom| operator(atom) == "in" && atom.get("value").is_some()),
        "in with `value`"
    );

    let check_operators = checks.iter().map(operator).collect::<BTreeSet<_>>();
    assert_eq!(check_operators, BTreeSet::from(["eq", "in"]));
    assert!(
        checks
            .iter()
            .any(|atom| operator(atom) == "eq" && atom.get("claim").is_some()),
        "eq check on a claim"
    );
    assert!(
        checks
            .iter()
            .any(|atom| operator(atom) == "eq" && atom.get("value").is_some()),
        "eq check on a value"
    );
    assert!(
        checks
            .iter()
            .any(|atom| operator(atom) == "in" && atom.get("values").is_some()),
        "in check"
    );

    let editor_read = imported
        .permissions
        .iter()
        .find(|permission| permission.action == Action::Read && permission.description.is_some())
        .expect("the editor read permission has a description");
    assert_eq!(editor_read.filters.as_ref().unwrap().as_array().unwrap().len(), 14);

    assert!(
        imported
            .permissions
            .iter()
            .any(|permission| permission.field_names().unwrap().is_empty()),
        "a permission may grant no fields"
    );

    Ok(())
}

#[laravel::test]
async fn the_complete_config_is_stable(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let imported = import_full(&app).await?;

    let title_binding = imported
        .bindings
        .iter()
        .find(|(resource, field, _)| resource == "articles" && field == "title")
        .map(|(_, _, binding)| binding)
        .expect("articles.title binding");
    assert_eq!(title_binding.section.as_deref(), Some("Content"));
    assert_eq!(title_binding.position, Some(0));

    let status_binding = imported
        .bindings
        .iter()
        .find(|(resource, field, _)| resource == "articles" && field == "status")
        .map(|(_, _, binding)| binding)
        .expect("articles.status binding");
    assert_eq!(status_binding.section.as_deref(), Some("Publishing"));
    assert_eq!(status_binding.position, Some(1));

    // Nothing in the file differs from what was stored, so a second pass has nothing to do.
    let config = TempConfig::with(FULL);
    app.command(&config.import(""))
        .await
        .assert_successful()
        .assert_output_contains("No changes");
    app.command(&config.import("--apply --prune --yes"))
        .await
        .assert_successful()
        .assert_output_contains("No changes");

    events.assert_dispatched_times::<app::events::ResourceCreated>(section_len("resources"));
    events.assert_dispatched_times::<app::events::FieldCreated>(section_len("fields"));
    events.assert_not_dispatched::<app::events::ResourceDeleted>();

    Ok(())
}
