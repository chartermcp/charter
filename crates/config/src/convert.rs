//! Conversions from the parsed config wire types (`crate::types`, the
//! YAML/TOML shape) into the shared `types::Create*Input` DTOs that
//! `registry::{Resources,Fields,Permissions}::validate_shape` accept.
//!
//! These are the DB-free validation entry points documented on each of
//! `registry::Resources`, `registry::Fields`, and `registry::Permissions` —
//! built specifically so `crate::sync::import` can validate a row before
//! running its own upsert SQL (see the call sites in `sync.rs`) without
//! needing a `db::Database` handle or duplicating the rule list HTTP/MCP
//! already enforce via `registry`.
//!
//! The two formats don't line up field-for-field, so each conversion below is
//! explicit about the gaps rather than papering over them:
//!
//! - `Resource` converts via a plain `impl From<&Resource> for
//!   types::CreateResourceInput` — a reference is a "fundamental" type under
//!   Rust's orphan rules, so `&Resource` (a local type) is enough to make the
//!   impl legal even though `CreateResourceInput` itself is foreign (defined
//!   in the `types` crate). `Field` and `Permission` need an extra `Uuid`
//!   alongside the reference (see the next bullet), and a *tuple* of
//!   `(&Field, Uuid)` is not fundamental the same way `&Field` alone is — the
//!   orphan rules only special-case `&`/`&mut`/`Box` wrappers, not arbitrary
//!   generic containers like tuples — so `impl From<(&Field, Uuid)> for
//!   types::CreateFieldInput` is rejected by rustc (E0117) even though one of
//!   the tuple's elements is local. [`field_input`] and [`permission_input`]
//!   are plain functions instead, taking the same two pieces of information
//!   as parameters rather than packing them into a tuple `Self` type.
//! - Config's booleans (`enabled`, `required`, `sortable`, …) always resolve
//!   to a concrete `bool` at parse time — every one of them has either a
//!   literal default or `#[serde(default)]` (see `crate::types`). The
//!   `Create*Input` DTOs use `Option<bool>` to mean "absent key, fall back to
//!   the SQL column default" (see the doc on `types::CreateResourceInput`).
//!   Since config never has that "absent" state, every such field converts to
//!   `Some(value)`, never `None`.
//! - `CreateFieldInput`/`CreatePermissionInput` carry `resource_id: Uuid`, a
//!   database foreign key. Config instead references its resource by name
//!   (`resource_name`) and only `import()` resolves that name to a UUID
//!   (`resource_ids` in `sync.rs`) — this module has no database handle to do
//!   that resolution itself. So [`field_input`]/[`permission_input`] take the
//!   resolved `Uuid` as an explicit parameter rather than silently defaulting
//!   it to `Uuid::nil()`. In practice `validate_shape` never inspects
//!   `resource_id` (it only checks the shape of the entity itself), but
//!   requiring the real value keeps this conversion honest about what it
//!   does and doesn't know.
//! - `config::types::FieldType` and `config::types::Action` are already
//!   closed enums enforced by serde at parse time (see `crate::types`), so
//!   converting to the `String`-typed `field_type`/`action` on the `types`
//!   DTOs can never produce an out-of-vocabulary value. That's exactly why
//!   `registry::Fields::validate_shape`/`registry::Permissions::validate_shape`
//!   skip the `one_of` allow-list check those DTOs would otherwise need — see
//!   their doc comments in `crates/registry/src/{fields,permissions}.rs`.
//! - `generated_from`/`relations` are typed structs in config
//!   (`GeneratedFrom`/`Relation`) but untyped `Value` on the DTO (matching the
//!   jsonb column). Both structs are plain string data, so
//!   `serde_json::to_value` cannot realistically fail for them; the
//!   `unwrap_or(Value::Null)` fallback exists only to keep these conversions
//!   infallible (matching `From`'s signature) without reaching for
//!   `clippy::unwrap_used`-denied `.unwrap()`.

use serde_json::Value;
use uuid::Uuid;

use crate::types::{Field, Permission, Resource};

impl From<&Resource> for types::CreateResourceInput {
    fn from(r: &Resource) -> Self {
        Self {
            name: r.name.clone(),
            description: r.description.clone(),
            enabled: Some(r.enabled),
            read_only: Some(r.read_only),
            allow_anonymous_access: Some(r.allow_anonymous_access),
        }
    }
}

/// Convert a config `Field` plus its already-resolved `resource_id` into
/// `CreateFieldInput`. See the module doc for why this is a plain function
/// rather than a `From` impl.
pub(crate) fn field_input(f: &Field, resource_id: Uuid) -> types::CreateFieldInput {
    types::CreateFieldInput {
        resource_id,
        name: f.name.clone(),
        field_type: f.ty.as_str().to_owned(),
        required: Some(f.required),
        sortable: Some(f.sortable),
        searchable: Some(f.searchable),
        unique: Some(f.unique),
        display_name: f.display_name.clone(),
        description: f.description.clone(),
        content_type: f.content_type.clone(),
        default_value: if f.default_value.is_null() {
            None
        } else {
            Some(f.default_value.clone())
        },
        enum_values: if f.enum_values.is_empty() {
            None
        } else {
            Some(f.enum_values.clone())
        },
        validations: if f.validations.is_empty() {
            None
        } else {
            Some(f.validations.clone())
        },
        generated_from: f
            .generated_from
            .as_ref()
            .map(|g| serde_json::to_value(g).unwrap_or(Value::Null)),
        relations: f
            .relations
            .as_ref()
            .map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
    }
}

/// Convert a config `Permission` plus its already-resolved `resource_id`
/// into `CreatePermissionInput`. See the module doc for why this is a plain
/// function rather than a `From` impl.
pub(crate) fn permission_input(p: &Permission, resource_id: Uuid) -> types::CreatePermissionInput {
    types::CreatePermissionInput {
        resource_id,
        role: p.role.clone(),
        action: p.action.as_str().to_owned(),
        fields: p.fields.clone(),
        filters: if p.filters.is_empty() {
            None
        } else {
            Some(p.filters.clone())
        },
        checks: if p.checks.is_empty() {
            None
        } else {
            Some(p.checks.clone())
        },
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use uuid::Uuid;

    use crate::types::{Action, FieldType, GeneratedFrom, Relation};

    use super::{Field, Permission, Resource};

    #[test]
    fn resource_conversion_maps_every_field() {
        let r = Resource {
            name: "posts".to_owned(),
            description: Some("Blog posts".to_owned()),
            enabled: true,
            read_only: true,
            allow_anonymous_access: true,
        };
        let input = types::CreateResourceInput::from(&r);
        assert_eq!(input.name, "posts");
        assert_eq!(input.description.as_deref(), Some("Blog posts"));
        assert_eq!(input.enabled, Some(true));
        assert_eq!(input.read_only, Some(true));
        assert_eq!(input.allow_anonymous_access, Some(true));
    }

    #[test]
    fn field_conversion_maps_every_field() {
        let resource_id = Uuid::new_v4();
        let f = Field {
            resource_name: "posts".to_owned(),
            name: "title".to_owned(),
            ty: FieldType::String,
            required: true,
            sortable: true,
            searchable: true,
            unique: true,
            display_name: Some("Title".to_owned()),
            description: Some("Post headline".to_owned()),
            content_type: Some("plain_text".to_owned()),
            default_value: json!("Untitled"),
            enum_values: vec![],
            validations: vec![json!({ "rule": "minLength", "value": 3 })],
            generated_from: Some(GeneratedFrom {
                source_field: "title".to_owned(),
                transform: "slug".to_owned(),
                prefix: Some("post-".to_owned()),
                suffix: None,
            }),
            relations: Some(Relation {
                resource: "users".to_owned(),
                field: "id".to_owned(),
                ty: "many-to-one".to_owned(),
                name: Some("author".to_owned()),
            }),
        };
        let input = super::field_input(&f, resource_id);
        assert_eq!(input.resource_id, resource_id);
        assert_eq!(input.name, "title");
        assert_eq!(input.field_type, "string");
        assert_eq!(input.required, Some(true));
        assert_eq!(input.sortable, Some(true));
        assert_eq!(input.searchable, Some(true));
        assert_eq!(input.unique, Some(true));
        assert_eq!(input.display_name.as_deref(), Some("Title"));
        assert_eq!(input.description.as_deref(), Some("Post headline"));
        assert_eq!(input.content_type.as_deref(), Some("plain_text"));
        assert_eq!(input.default_value, Some(json!("Untitled")));
        assert_eq!(input.enum_values, None);
        assert_eq!(
            input.validations,
            Some(vec![json!({ "rule": "minLength", "value": 3 })])
        );
        assert_eq!(
            input.generated_from,
            Some(json!({
                "sourceField": "title",
                "transform": "slug",
                "prefix": "post-",
            }))
        );
        assert_eq!(
            input.relations,
            Some(json!({
                "resource": "users",
                "field": "id",
                "type": "many-to-one",
                "name": "author",
            }))
        );
    }

    #[test]
    fn field_conversion_maps_empty_collections_to_none() {
        let f = Field {
            resource_name: "posts".to_owned(),
            name: "status".to_owned(),
            ty: FieldType::Enum,
            required: false,
            sortable: false,
            searchable: false,
            unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: Value::Null,
            enum_values: vec!["draft".to_owned(), "published".to_owned()],
            validations: vec![],
            generated_from: None,
            relations: None,
        };
        let input = super::field_input(&f, Uuid::nil());
        assert_eq!(
            input.enum_values,
            Some(vec!["draft".to_owned(), "published".to_owned()])
        );
        assert_eq!(input.validations, None);
        assert_eq!(input.default_value, None);
        assert_eq!(input.generated_from, None);
        assert_eq!(input.relations, None);
    }

    #[test]
    fn permission_conversion_maps_every_field() {
        let resource_id = Uuid::new_v4();
        let p = Permission {
            resource_name: "posts".to_owned(),
            role: "agent".to_owned(),
            action: Action::Import,
            fields: vec!["title".to_owned()],
            filters: vec![json!({ "field": "status", "operator": "eq", "value": "published" })],
            checks: vec![json!({ "field": "author_id", "operator": "eq", "claim": "id" })],
        };
        let input = super::permission_input(&p, resource_id);
        assert_eq!(input.resource_id, resource_id);
        assert_eq!(input.role, "agent");
        assert_eq!(input.action, "import");
        assert_eq!(input.fields, vec!["title".to_owned()]);
        assert_eq!(
            input.filters,
            Some(vec![
                json!({ "field": "status", "operator": "eq", "value": "published" })
            ])
        );
        assert_eq!(
            input.checks,
            Some(vec![
                json!({ "field": "author_id", "operator": "eq", "claim": "id" })
            ])
        );
    }

    #[test]
    fn permission_conversion_maps_empty_collections_to_none() {
        let p = Permission {
            resource_name: "posts".to_owned(),
            role: "user".to_owned(),
            action: Action::Delete,
            fields: vec![],
            filters: vec![],
            checks: vec![],
        };
        let input = super::permission_input(&p, Uuid::nil());
        assert_eq!(input.filters, None);
        assert_eq!(input.checks, None);
    }

    // The tests below exercise the conversion + `registry::*::validate_shape`
    // pair together — the actual behavior change this task introduces (see
    // the call sites in `sync.rs`'s `upsert_resource`/`upsert_field`/
    // `upsert_permission`). No database is needed: `validate_shape` is the
    // DB-free entry point documented on each of `registry::Resources`,
    // `registry::Fields`, and `registry::Permissions`.

    #[test]
    fn hyphenated_resource_name_fails_validation() {
        // Previously silently accepted (no app-level validation ran at all —
        // see the crate-level doc on `crate::sync::import`); now rejected the
        // same way the HTTP metadata API rejects it, because `identifier`
        // (used by both) requires letters/digits/underscores only.
        let r = Resource {
            name: "my-resource".to_owned(),
            description: None,
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
        };
        let input = types::CreateResourceInput::from(&r);
        let err = registry::Resources::validate_shape(&input)
            .expect_err("hyphenated name is not identifier-safe");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "name" && e.code == "invalid_identifier"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn permission_with_import_action_passes_validation() {
        // Regression guard for the `HTTP_ACTIONS` trap documented on
        // `registry::rules::HTTP_ACTIONS` and on `upsert_permission` in
        // `sync.rs`: `action: import` is only valid for config (see
        // `examples/homes.yaml`'s `role: agent, action: import` entry), and
        // must NOT be checked against the HTTP/MCP-only 4-verb allow-list.
        // `Permissions::validate_shape` is the entry point that skips it.
        let p = Permission {
            resource_name: "properties".to_owned(),
            role: "agent".to_owned(),
            action: Action::Import,
            fields: vec!["id".to_owned()],
            filters: vec![],
            checks: vec![],
        };
        let input = super::permission_input(&p, Uuid::nil());
        assert!(registry::Permissions::validate_shape(&input).is_ok());
    }

    #[test]
    fn enum_field_without_enum_values_fails_validation() {
        // `enumValues` (the YAML/TOML key — see `#[serde(rename_all =
        // "camelCase")]` on `crate::types::Field`) is required when
        // `type: enum`; an absent/empty list must fail the same
        // `registry::rules::check_field_shape` rule the HTTP metadata API
        // enforces.
        let f = Field {
            resource_name: "posts".to_owned(),
            name: "status".to_owned(),
            ty: FieldType::Enum,
            required: true,
            sortable: false,
            searchable: false,
            unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: Value::Null,
            enum_values: vec![],
            validations: vec![],
            generated_from: None,
            relations: None,
        };
        let input = super::field_input(&f, Uuid::nil());
        let err = registry::Fields::validate_shape(&input)
            .expect_err("enum type with no enumValues is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "enum_values" && e.code == "required"),
            "{:?}",
            err.errors
        );
    }

    /// Behavior-contract check (see the crate-level task doc): the shipped
    /// fixtures must keep passing the new validation step. Runs the same
    /// conversion + `validate_shape` pair `sync.rs`'s `upsert_*` functions
    /// run, just without a database, over every resource/field/permission in
    /// each example file.
    fn assert_config_validates(cfg: &crate::types::Config) {
        for r in &cfg.resources {
            let input = types::CreateResourceInput::from(r);
            registry::Resources::validate_shape(&input)
                .unwrap_or_else(|e| panic!("resource `{}`: {:?}", r.name, e.errors));
        }
        for f in &cfg.fields {
            let input = super::field_input(f, Uuid::nil());
            registry::Fields::validate_shape(&input).unwrap_or_else(|e| {
                panic!("field `{}.{}`: {:?}", f.resource_name, f.name, e.errors)
            });
        }
        for p in &cfg.permissions {
            let input = super::permission_input(p, Uuid::nil());
            registry::Permissions::validate_shape(&input).unwrap_or_else(|e| {
                panic!(
                    "permission `{} {} {}`: {:?}",
                    p.resource_name,
                    p.role,
                    p.action.as_str(),
                    e.errors
                )
            });
        }
    }

    #[test]
    fn homes_example_passes_validation() {
        let cfg =
            crate::from_yaml(include_str!("../../../examples/homes.yaml")).expect("parse yaml");
        assert_config_validates(&cfg);
    }

    #[test]
    fn config_example_passes_validation() {
        let cfg =
            crate::from_yaml(include_str!("../../../examples/config.yaml")).expect("parse yaml");
        assert_config_validates(&cfg);
    }
}
