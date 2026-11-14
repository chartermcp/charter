//! Auto-provision storage for one-to-one, one-to-many, and many-to-many
//! relations so config authors never name indexes or junction tables.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::db::{
    AttachField, Cardinality, CreateField, Database, Fields, RelationConfig, ResourceField,
    ResourceFields, Resources, SchemaManager, UpdateField, create_table_sql, data_gin_index_sql,
    data_key_index_sql, inverse_fk_field, junction_fk_keys, junction_table_name,
    relation_needs_data_key_index, safe_table_name,
};
use crate::registry::RegistryError;
use crate::registry_config::types::{Config, Field, FieldType, Relation};
use crate::types::Patch;

/// After config import upserts, create inverse FKs, unique indexes, and
/// junction tables implied by relation cardinalities.
pub(crate) async fn provision_from_config(
    pool: &crate::db::Pool,
    cfg: &Config,
    manager: &dyn SchemaManager,
) -> Result<(), crate::registry_config::Error> {
    let db: Arc<dyn Database> = Arc::new(crate::db::Postgres::new(pool.as_postgres().clone()));
    let fields = Fields::new(Arc::clone(&db));
    let resources = Resources::new(Arc::clone(&db));
    let bindings = ResourceFields::new(db);

    let field_defs: std::collections::HashMap<&str, &Field> =
        cfg.fields.iter().map(|f| (f.name.as_str(), f)).collect();

    for resource in &cfg.resources {
        if !resource.enabled {
            continue;
        }
        for binding in &resource.fields {
            let Some(field) = field_defs.get(binding.field.as_str()) else {
                continue;
            };
            if field.ty != FieldType::Relation {
                continue;
            }
            let Some(rel) = field.relations.as_ref() else {
                continue;
            };
            if let Err(err) = provision_bound_relation(
                manager,
                &fields,
                &resources,
                &bindings,
                &resource.name,
                field.name.as_str(),
                rel,
                binding.unique,
            )
            .await
            {
                return Err(map_provision_error(&field.name, err));
            }
        }
    }
    Ok(())
}

fn map_provision_error(field_name: &str, err: RegistryError) -> crate::registry_config::Error {
    match err {
        RegistryError::Validation(v) => {
            crate::registry_config::Error::validation("field", field_name.to_owned(), v)
        }
        other @ (RegistryError::NotFound
        | RegistryError::Bound { .. }
        | RegistryError::Database(_)
        | RegistryError::Json(_)) => {
            let mut v = crate::validation::Validator::new();
            v.push(
                "relations",
                "provision_failed",
                format!("failed to provision relation storage: {other}"),
            );
            let validation = match v.finish() {
                Err(errors) => errors,
                Ok(()) => crate::validation::ValidationErrors {
                    errors: vec![crate::validation::FieldError {
                        field: "relations".into(),
                        code: "provision_failed",
                        message: format!("failed to provision relation storage: {other}"),
                    }],
                },
            };
            crate::registry_config::Error::validation("field", field_name.to_owned(), validation)
        }
    }
}

/// Provision storage for one bound relation field (API attach or config).
#[expect(clippy::too_many_arguments)]
pub async fn provision_bound_relation(
    manager: &dyn SchemaManager,
    fields: &Fields,
    resources: &Resources,
    bindings: &ResourceFields,
    source_resource: &str,
    field_name: &str,
    rel: &Relation,
    binding_unique: bool,
) -> Result<(), RegistryError> {
    let cardinality = parse_cardinality(&rel.ty);
    match &cardinality {
        Cardinality::OneToOne => {
            manager
                .ensure_data_key_index(source_resource, field_name, true)
                .await?;
        }
        Cardinality::ManyToOne => {
            if relation_needs_data_key_index(&cardinality) {
                manager
                    .ensure_data_key_index(source_resource, field_name, binding_unique)
                    .await?;
            }
        }
        Cardinality::OneToMany => {
            ensure_inverse_fk(
                manager,
                fields,
                resources,
                bindings,
                source_resource,
                &rel.resource,
            )
            .await?;
        }
        Cardinality::ManyToMany => {
            ensure_junction(manager, source_resource, &rel.resource).await?;
        }
        Cardinality::Unknown(_) => {}
    }
    Ok(())
}

/// Same as [`provision_bound_relation`] from a live [`RelationConfig`].
#[expect(clippy::too_many_arguments)]
pub async fn provision_bound_relation_config(
    manager: &dyn SchemaManager,
    fields: &Fields,
    resources: &Resources,
    bindings: &ResourceFields,
    source_resource: &str,
    field_name: &str,
    rel: &RelationConfig,
    binding_unique: bool,
) -> Result<(), RegistryError> {
    let typed = Relation {
        resource: rel.resource.clone(),
        field: rel.field.clone(),
        ty: rel.cardinality.as_str().to_owned(),
        name: rel.name.clone(),
    };
    provision_bound_relation(
        manager,
        fields,
        resources,
        bindings,
        source_resource,
        field_name,
        &typed,
        binding_unique,
    )
    .await
}

/// Provision storage after an HTTP/MCP field attach using the [`Database`] port.
#[expect(clippy::too_many_arguments)]
pub async fn provision_after_attach(
    db: &dyn Database,
    fields: &Fields,
    resources: &Resources,
    bindings: &ResourceFields,
    source_resource: &str,
    row: &ResourceField,
    rel: &RelationConfig,
) -> Result<(), RegistryError> {
    match &rel.cardinality {
        Cardinality::OneToOne => {
            let (_, sql) = data_key_index_sql(source_resource, &row.name, true)
                .map_err(RegistryError::Database)?;
            db.execute(&sql, &[])
                .await
                .map_err(|e| RegistryError::Database(e.into()))?;
        }
        Cardinality::ManyToOne | Cardinality::Unknown(_) => {}
        Cardinality::OneToMany => {
            ensure_inverse_fk_via_db(
                db,
                fields,
                resources,
                bindings,
                source_resource,
                &rel.resource,
            )
            .await?;
        }
        Cardinality::ManyToMany => {
            ensure_junction_via_db(db, source_resource, &rel.resource).await?;
        }
    }
    Ok(())
}

async fn ensure_inverse_fk_via_db(
    db: &dyn Database,
    fields: &Fields,
    resources: &Resources,
    bindings: &ResourceFields,
    parent_resource: &str,
    child_resource: &str,
) -> Result<(), RegistryError> {
    let Some(child) = resources.find(child_resource).await? else {
        return Ok(());
    };
    if let Some(existing) = child.fields.iter().find(|f| {
        f.relation()
            .is_some_and(|rel| rel.cardinality.stores_local_fk() && rel.resource == parent_resource)
    }) {
        let (_, sql) = data_key_index_sql(child_resource, &existing.name, existing.is_unique)
            .map_err(RegistryError::Database)?;
        db.execute(&sql, &[])
            .await
            .map_err(|e| RegistryError::Database(e.into()))?;
        return Ok(());
    }
    let preferred = inverse_fk_field(parent_resource);
    let field_id = match fields.get_by_name(&preferred).await? {
        Some(existing)
            if existing.relation().is_some_and(|rel| {
                rel.cardinality.stores_local_fk() && rel.resource == parent_resource
            }) =>
        {
            existing.id
        }
        Some(_) => {
            create_inverse_field(
                fields,
                &format!("{parent_resource}_id_for_{child_resource}"),
                parent_resource,
            )
            .await?
        }
        None => create_inverse_field(fields, &preferred, parent_resource).await?,
    };
    if bindings.get(child.resource.id, field_id).await?.is_none() {
        let attached = bindings
            .attach(AttachField {
                resource_id: child.resource.id,
                field_id,
                required: Some(false),
                sortable: Some(false),
                searchable: Some(false),
                is_unique: Some(false),
                default_value: None,
                validations: None,
                generated_from: None,
            })
            .await?;
        let (_, sql) = data_key_index_sql(child_resource, &attached.name, false)
            .map_err(RegistryError::Database)?;
        db.execute(&sql, &[])
            .await
            .map_err(|e| RegistryError::Database(e.into()))?;
    }
    Ok(())
}

async fn ensure_junction_via_db(
    db: &dyn Database,
    left_resource: &str,
    right_resource: &str,
) -> Result<(), RegistryError> {
    let table = junction_table_name(left_resource, right_resource);
    let safe = safe_table_name(&table);
    if !safe.starts_with(crate::db::RELATION_JUNCTION_PREFIX) {
        return Err(RegistryError::Database(crate::db::Error::Internal(
            format!("junction table `{safe}` must start with `rel_`"),
        )));
    }
    db.execute(&create_table_sql(&safe), &[])
        .await
        .map_err(|e| RegistryError::Database(e.into()))?;
    let (_, gin) = data_gin_index_sql(&safe);
    db.execute(&gin, &[])
        .await
        .map_err(|e| RegistryError::Database(e.into()))?;
    let (left_key, right_key) = junction_fk_keys(left_resource, right_resource);
    let (_, left_idx) =
        data_key_index_sql(&table, &left_key, false).map_err(RegistryError::Database)?;
    db.execute(&left_idx, &[])
        .await
        .map_err(|e| RegistryError::Database(e.into()))?;
    let (_, right_idx) =
        data_key_index_sql(&table, &right_key, false).map_err(RegistryError::Database)?;
    db.execute(&right_idx, &[])
        .await
        .map_err(|e| RegistryError::Database(e.into()))?;
    let left = left_key.replace('\'', "''");
    let right = right_key.replace('\'', "''");
    let index_name = safe_table_name(&format!("idx_{safe}_{left_key}_{right_key}_unique"));
    let pair = format!(
        r#"CREATE UNIQUE INDEX IF NOT EXISTS "{index_name}" ON "{safe}" ((data->>'{left}'), (data->>'{right}')) WHERE deleted_at IS NULL"#
    );
    db.execute(&pair, &[])
        .await
        .map_err(|e| RegistryError::Database(e.into()))?;
    Ok(())
}

fn parse_cardinality(ty: &str) -> Cardinality {
    match ty {
        "many-to-one" => Cardinality::ManyToOne,
        "one-to-one" => Cardinality::OneToOne,
        "one-to-many" => Cardinality::OneToMany,
        "many-to-many" => Cardinality::ManyToMany,
        other => Cardinality::Unknown(other.to_owned()),
    }
}

async fn ensure_inverse_fk(
    manager: &dyn SchemaManager,
    fields: &Fields,
    resources: &Resources,
    bindings: &ResourceFields,
    parent_resource: &str,
    child_resource: &str,
) -> Result<(), RegistryError> {
    let Some(child) = resources.find(child_resource).await? else {
        return Ok(());
    };

    if let Some(existing) = child.fields.iter().find(|f| {
        f.relation()
            .is_some_and(|rel| rel.cardinality.stores_local_fk() && rel.resource == parent_resource)
    }) {
        manager
            .ensure_data_key_index(child_resource, &existing.name, existing.is_unique)
            .await?;
        return Ok(());
    }

    let preferred = inverse_fk_field(parent_resource);
    let field_id = match fields.get_by_name(&preferred).await? {
        Some(existing)
            if existing.relation().is_some_and(|rel| {
                rel.cardinality.stores_local_fk() && rel.resource == parent_resource
            }) =>
        {
            existing.id
        }
        Some(existing) if existing.field_type == "relation" && existing.relations.is_none() => {
            fields
                .update(
                    existing.id,
                    UpdateField {
                        relations: Patch::Set(json!({
                            "resource": parent_resource,
                            "field": "id",
                            "type": "many-to-one",
                        })),
                        ..Default::default()
                    },
                )
                .await?;
            existing.id
        }
        Some(_) => {
            create_inverse_field(
                fields,
                &format!("{parent_resource}_id_for_{child_resource}"),
                parent_resource,
            )
            .await?
        }
        None => create_inverse_field(fields, &preferred, parent_resource).await?,
    };

    if bindings.get(child.resource.id, field_id).await?.is_none() {
        let row = bindings
            .attach(AttachField {
                resource_id: child.resource.id,
                field_id,
                required: Some(false),
                sortable: Some(false),
                searchable: Some(false),
                is_unique: Some(false),
                default_value: None,
                validations: None,
                generated_from: None,
            })
            .await?;
        manager
            .ensure_data_key_index(child_resource, &row.name, false)
            .await?;
    }
    Ok(())
}

async fn create_inverse_field(
    fields: &Fields,
    name: &str,
    parent_resource: &str,
) -> Result<Uuid, RegistryError> {
    if let Some(existing) = fields.get_by_name(name).await? {
        return Ok(existing.id);
    }
    let row = fields
        .create(CreateField {
            name: name.to_owned(),
            field_type: "relation".to_owned(),
            display_name: None,
            description: Some(format!("Inverse FK to `{parent_resource}`")),
            content_type: None,
            enum_values: None,
            relations: Some(json!({
                "resource": parent_resource,
                "field": "id",
                "type": "many-to-one",
            })),
        })
        .await?;
    Ok(row.id)
}

async fn ensure_junction(
    manager: &dyn SchemaManager,
    left_resource: &str,
    right_resource: &str,
) -> Result<(), RegistryError> {
    let table = junction_table_name(left_resource, right_resource);
    let (left_key, right_key) = junction_fk_keys(left_resource, right_resource);
    manager.ensure_junction_table(&table).await?;
    manager.ensure_data_gin_index(&table).await?;
    manager
        .ensure_data_key_index(&table, &left_key, false)
        .await?;
    manager
        .ensure_data_key_index(&table, &right_key, false)
        .await?;
    manager
        .ensure_junction_pair_unique(&table, &left_key, &right_key)
        .await?;
    Ok(())
}

/// Resolve the child FK field name for a one-to-many declared on `parent`.
pub async fn resolve_inverse_fk_name(
    resources: &Resources,
    parent_resource: &str,
    child_resource: &str,
) -> Result<Option<String>, RegistryError> {
    let Some(child) = resources.find(child_resource).await? else {
        return Ok(None);
    };
    let preferred = inverse_fk_field(parent_resource);
    let mut fallback = None;
    for f in &child.fields {
        let Some(rel) = f.relation() else {
            continue;
        };
        if rel.cardinality.stores_local_fk() && rel.resource == parent_resource {
            if f.name == preferred {
                return Ok(Some(f.name.clone()));
            }
            if fallback.is_none() {
                fallback = Some(f.name.clone());
            }
        }
    }
    Ok(fallback.or(Some(preferred)))
}

/// Collect relation field names that must not be persisted on the parent row.
#[must_use]
pub fn virtual_relation_keys(fields: &[ResourceField]) -> HashSet<String> {
    fields
        .iter()
        .filter_map(|f| {
            let rel = f.relation()?;
            rel.cardinality.is_to_many().then(|| f.name.clone())
        })
        .collect()
}

/// Strip virtual relation keys from a write blob; return them for set-sync.
#[must_use]
pub fn split_virtual_relations(
    fields: &[ResourceField],
    attrs: &mut Map<String, Value>,
) -> Map<String, Value> {
    let keys = virtual_relation_keys(fields);
    let mut virtuals = Map::new();
    for key in keys {
        if let Some(value) = attrs.remove(&key) {
            virtuals.insert(key, value);
        }
    }
    virtuals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_keys_only_to_many() {
        let now = chrono::Utc::now();
        let fields = vec![
            ResourceField {
                id: Uuid::nil(),
                field_id: Uuid::nil(),
                resource_id: Uuid::nil(),
                name: "author_id".into(),
                field_type: "relation".into(),
                required: false,
                sortable: false,
                searchable: false,
                is_unique: false,
                display_name: None,
                description: None,
                content_type: None,
                default_value: None,
                enum_values: None,
                validations: None,
                generated_from: None,
                relations: Some(json!({"resource":"users","field":"id","type":"many-to-one"})),
                created_at: now,
                updated_at: now,
            },
            ResourceField {
                id: Uuid::nil(),
                field_id: Uuid::nil(),
                resource_id: Uuid::nil(),
                name: "tags".into(),
                field_type: "relation".into(),
                required: false,
                sortable: false,
                searchable: false,
                is_unique: false,
                display_name: None,
                description: None,
                content_type: None,
                default_value: None,
                enum_values: None,
                validations: None,
                generated_from: None,
                relations: Some(json!({"resource":"tags","field":"id","type":"many-to-many"})),
                created_at: now,
                updated_at: now,
            },
        ];
        let keys = virtual_relation_keys(&fields);
        assert!(!keys.contains("author_id"));
        assert!(keys.contains("tags"));
    }
}
