//! Turns parsed config into the shared `Create*Input` DTOs, so an import can be
//! validated before any SQL runs.
//!
//! Permissions also need a resolved `resource_id`, which the orphan rules
//! won't allow as a `From` impl, so that one is a plain function.

use serde_json::Value;
use uuid::Uuid;

use crate::registry_config::types::{Field, FieldBinding, GeneratedFrom, Permission, Resource};

impl From<&Resource> for kernel::types::CreateResourceInput {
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

/// Converts a `Field` definition into `CreateFieldInput`.
pub(crate) fn field_input(f: &Field) -> kernel::types::CreateFieldInput {
    kernel::types::CreateFieldInput {
        name: f.name.clone(),
        field_type: f.ty.as_str().to_owned(),
        display_name: f.display_name.clone(),
        description: f.description.clone(),
        content_type: f.content_type.clone(),
        enum_values: if f.enum_values.is_empty() {
            None
        } else {
            Some(f.enum_values.clone())
        },
        relations: f
            .relations
            .as_ref()
            .map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
    }
}

/// Converts a `FieldBinding` into `AttachFieldInput`.
pub(crate) fn binding_input(b: &FieldBinding) -> kernel::types::AttachFieldInput {
    kernel::types::AttachFieldInput {
        field: b.field.clone(),
        required: Some(b.required),
        sortable: Some(b.sortable),
        searchable: Some(b.searchable),
        unique: Some(b.unique),
        default_value: if b.default_value.is_null() {
            None
        } else {
            Some(b.default_value.clone())
        },
        validations: if b.validations.is_empty() {
            None
        } else {
            Some(b.validations.clone())
        },
        generated_from: b.generated_from.as_ref().map(generated_from_value),
    }
}

/// Renders a `GeneratedFrom` as the JSON shape stored in the
/// `generated_from` column and checked by
/// `crate::registry::rules::check_binding_shape`: `source_field` in `snake_case`,
/// unlike the camelCase `GeneratedFrom` derives for TOML.
pub(crate) fn generated_from_value(g: &GeneratedFrom) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("source_field".to_owned(), Value::String(g.source_field.clone()));
    obj.insert("transform".to_owned(), Value::String(g.transform.clone()));
    if let Some(prefix) = &g.prefix {
        obj.insert("prefix".to_owned(), Value::String(prefix.clone()));
    }
    if let Some(suffix) = &g.suffix {
        obj.insert("suffix".to_owned(), Value::String(suffix.clone()));
    }
    Value::Object(obj)
}

/// Converts a `Permission` into `CreatePermissionInput`, filling in the
/// resolved `resource_id` (see the module doc for why this isn't a `From`
/// impl).
pub(crate) fn permission_input(p: &Permission, resource_id: Uuid) -> kernel::types::CreatePermissionInput {
    kernel::types::CreatePermissionInput {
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
    use serde_json::json;
    use uuid::Uuid;

    use crate::registry_config::types::{Action, FieldType, GeneratedFrom, Relation};

    use super::{Field, FieldBinding, Permission, Resource};

    #[test]
    fn resource_conversion_maps_every_field() {
        let r = Resource {
            name: "posts".to_owned(),
            description: Some("Blog posts".to_owned()),
            enabled: true,
            read_only: true,
            allow_anonymous_access: true,
            fields: vec![],
        };
        let input = kernel::types::CreateResourceInput::from(&r);
        assert_eq!(input.name, "posts");
        assert_eq!(input.description.as_deref(), Some("Blog posts"));
        assert_eq!(input.enabled, Some(true));
        assert_eq!(input.read_only, Some(true));
        assert_eq!(input.allow_anonymous_access, Some(true));
    }

    #[test]
    fn field_conversion_maps_every_field() {
        let f = Field {
            name: "title".to_owned(),
            ty: FieldType::String,
            display_name: Some("Title".to_owned()),
            description: Some("Post headline".to_owned()),
            content_type: Some("plain_text".to_owned()),
            enum_values: vec![],
            relations: Some(Relation {
                resource: "users".to_owned(),
                field: "id".to_owned(),
                ty: "many-to-one".to_owned(),
                name: Some("author".to_owned()),
                on_delete: None,
            }),
        };
        let input = super::field_input(&f);
        assert_eq!(input.name, "title");
        assert_eq!(input.field_type, "string");
        assert_eq!(input.display_name.as_deref(), Some("Title"));
        assert_eq!(input.description.as_deref(), Some("Post headline"));
        assert_eq!(input.content_type.as_deref(), Some("plain_text"));
        assert_eq!(input.enum_values, None);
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
            name: "status".to_owned(),
            ty: FieldType::Enum,
            display_name: None,
            description: None,
            content_type: None,
            enum_values: vec!["draft".to_owned(), "published".to_owned()],
            relations: None,
        };
        let input = super::field_input(&f);
        assert_eq!(
            input.enum_values,
            Some(vec!["draft".to_owned(), "published".to_owned()])
        );
        assert_eq!(input.relations, None);
    }

    #[test]
    fn binding_conversion_maps_every_field() {
        let b = FieldBinding {
            field: "title".to_owned(),
            required: true,
            sortable: true,
            searchable: true,
            unique: true,
            unique_with: vec![],
            default_value: json!("Untitled"),
            validations: vec![json!({ "rule": "minLength", "value": 3 })],
            generated_from: Some(GeneratedFrom {
                source_field: "title".to_owned(),
                transform: "slug".to_owned(),
                prefix: Some("post-".to_owned()),
                suffix: None,
            }),
        };
        let input = super::binding_input(&b);
        assert_eq!(input.field, "title");
        assert_eq!(input.required, Some(true));
        assert_eq!(input.sortable, Some(true));
        assert_eq!(input.searchable, Some(true));
        assert_eq!(input.unique, Some(true));
        assert_eq!(input.default_value, Some(json!("Untitled")));
        assert_eq!(
            input.validations,
            Some(vec![json!({ "rule": "minLength", "value": 3 })])
        );
        assert_eq!(
            input.generated_from,
            Some(json!({
                "source_field": "title",
                "transform": "slug",
                "prefix": "post-",
            }))
        );
    }

    #[test]
    fn binding_conversion_maps_empty_collections_to_none() {
        let b = FieldBinding {
            field: "status".to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            unique: false,
            unique_with: vec![],
            default_value: serde_json::Value::Null,
            validations: vec![],
            generated_from: None,
        };
        let input = super::binding_input(&b);
        assert_eq!(input.validations, None);
        assert_eq!(input.default_value, None);
        assert_eq!(input.generated_from, None);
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
            Some(vec![json!({ "field": "author_id", "operator": "eq", "claim": "id" })])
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

    // The tests below exercise the conversion + `crate::registry::*::validate_shape`
    // pair together, the same as `sync.rs`'s `upsert_*` functions. No
    // database is needed: `validate_shape` is DB-free.

    #[test]
    fn hyphenated_resource_name_fails_validation() {
        // Rejected the same way the HTTP metadata API rejects it: `identifier`
        // requires letters/digits/underscores only.
        let r = Resource {
            name: "my-resource".to_owned(),
            description: None,
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
            fields: vec![],
        };
        let input = kernel::types::CreateResourceInput::from(&r);
        let err =
            crate::registry::Resources::validate_shape(&input).expect_err("hyphenated name is not identifier-safe");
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
        // `action: import` is only valid for config, not HTTP/MCP's 4-verb
        // allow-list — `Permissions::validate_shape` must skip that check.
        let p = Permission {
            resource_name: "properties".to_owned(),
            role: "agent".to_owned(),
            action: Action::Import,
            fields: vec!["id".to_owned()],
            filters: vec![],
            checks: vec![],
        };
        let input = super::permission_input(&p, Uuid::nil());
        assert!(crate::registry::Permissions::validate_shape(&input).is_ok());
    }

    #[test]
    fn enum_field_without_enum_values_fails_validation() {
        // `enumValues` is required when `type: enum`; an empty list must fail
        // the same rule the HTTP metadata API enforces.
        let f = Field {
            name: "status".to_owned(),
            ty: FieldType::Enum,
            display_name: None,
            description: None,
            content_type: None,
            enum_values: vec![],
            relations: None,
        };
        let input = super::field_input(&f);
        let err = crate::registry::Fields::validate_shape(&input).expect_err("enum type with no enumValues is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "enum_values" && e.code == "required"),
            "{:?}",
            err.errors
        );
    }

    /// Runs the same conversion + `validate_shape` pair `sync.rs`'s `upsert_*`
    /// functions run, without a database, over every entry in `cfg`.
    fn assert_config_validates(cfg: &crate::registry_config::types::Config) {
        for r in &cfg.resources {
            let input = kernel::types::CreateResourceInput::from(r);
            crate::registry::Resources::validate_shape(&input)
                .unwrap_or_else(|e| panic!("resource `{}`: {:?}", r.name, e.errors));

            let sibling_names: Vec<&str> = r.fields.iter().map(|b| b.field.as_str()).collect();
            for b in &r.fields {
                let siblings: Vec<&str> = sibling_names.iter().copied().filter(|name| *name != b.field).collect();
                let input = super::binding_input(b);
                crate::registry::ResourceFields::validate_shape(&input, &siblings)
                    .unwrap_or_else(|e| panic!("binding `{}.{}`: {:?}", r.name, b.field, e.errors));
            }
        }
        for f in &cfg.fields {
            let input = super::field_input(f);
            crate::registry::Fields::validate_shape(&input)
                .unwrap_or_else(|e| panic!("field `{}`: {:?}", f.name, e.errors));
            if let Some(rel) = &f.relations {
                assert!(
                    crate::registry::auth_users::is_auth_users(&rel.resource)
                        || cfg.resources.iter().any(|r| r.name == rel.resource),
                    "field `{}` targets unknown resource `{}`",
                    f.name,
                    rel.resource
                );
            }
        }
        for p in &cfg.permissions {
            let input = super::permission_input(p, Uuid::nil());
            let known: Vec<&str> = if crate::registry::auth_users::is_auth_users(&p.resource_name) {
                vec![
                    crate::registry::auth_users::FIELD_NAME,
                    crate::registry::auth_users::FIELD_EMAIL,
                ]
            } else {
                cfg.resources
                    .iter()
                    .find(|r| r.name == p.resource_name)
                    .map(|r| r.fields.iter().map(|b| b.field.as_str()).collect())
                    .unwrap_or_default()
            };
            crate::registry::Permissions::validate_shape_with_fields(&input, &known).unwrap_or_else(|e| {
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
            crate::registry_config::from_toml(include_str!("../../tests/fixtures/homes.toml")).expect("parse toml");
        assert_config_validates(&cfg);
    }

    #[test]
    fn config_example_passes_validation() {
        let cfg =
            crate::registry_config::from_toml(include_str!("../../tests/fixtures/config.toml")).expect("parse toml");
        assert_config_validates(&cfg);
    }

    #[test]
    fn pocket_example_passes_validation() {
        let cfg =
            crate::registry_config::from_toml(include_str!("../../tests/fixtures/pocket.toml")).expect("parse toml");
        assert_config_validates(&cfg);
    }
}
