//! Creating and changing resources.

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;

use crate::events::{ResourceCreated, ResourceDeleted, ResourceDisabled, ResourceEnabled};
use crate::models::Resource;
use crate::support::names;

pub const MAX_DESCRIPTION: usize = 500;

#[derive(Clone, Debug)]
pub struct NewResource {
    pub name: String,
    pub enabled: bool,
    pub description: Option<String>,
    pub read_only: bool,
    pub allow_anonymous_access: bool,
}

/// Refuse a name that is reserved, or that an existing table already uses without being a
/// resource, so a resource can never take over `users` or any other table the app owns.
pub async fn validate_name(name: &str) -> Result<(), String> {
    names::validate_resource_name(name)?;

    let name = names::normalize_identifier(name);
    names::validate_resource_name(&name)?;
    let taken = Resource::query()
        .filter(Resource::name.eq(name.as_str()))
        .first()
        .await
        .map_err(|error| error.to_string())?
        .is_some();

    if taken {
        return Ok(());
    }

    let table_exists = db::default_connection()
        .map_err(|error| error.to_string())?
        .schema()
        .has_table(&name)
        .await
        .map_err(|error| error.to_string())?;

    if table_exists {
        return Err(format!("a table named `{name}` already exists and is not a resource"));
    }

    Ok(())
}

pub async fn create(input: NewResource) -> laravel::Result<Resource> {
    validate_name(&input.name).await.map_err(laravel::Error::msg)?;
    let name = names::normalize_identifier(&input.name);
    if name_is_taken(&name).await? {
        return Err(laravel::Error::msg(format!("a resource named `{name}` already exists")));
    }
    let description = optional_description(input.description)?;

    let resource = create!(Resource {
        name: input.name,
        enabled: input.enabled,
        description,
        read_only: input.read_only,
        allow_anonymous_access: input.allow_anonymous_access,
    })
    .await?;

    ResourceCreated {
        resource: resource.clone(),
    }
    .dispatch()
    .await?;

    Ok(resource)
}

/// Returns `None` when the resource already is in the requested state.
pub async fn set_enabled(id: Uuid, enabled: bool) -> laravel::Result<Option<Resource>> {
    let mut resource = Resource::find_live_or_fail(id).await?;

    if resource.enabled == enabled {
        return Ok(None);
    }

    update!(resource { enabled: enabled }).await?;

    if enabled {
        ResourceEnabled {
            resource: resource.clone(),
        }
        .dispatch()
        .await?;
    } else {
        ResourceDisabled {
            resource: resource.clone(),
        }
        .dispatch()
        .await?;
    }

    Ok(Some(resource))
}

pub async fn delete(id: Uuid) -> laravel::Result<Resource> {
    let mut resource = Resource::find_live_or_fail(id).await?;

    resource.soft_delete().await?;

    ResourceDeleted {
        resource: resource.clone(),
    }
    .dispatch()
    .await?;

    Ok(resource)
}

/// Whether a live resource already uses this name.
pub(crate) async fn name_is_taken(name: &str) -> laravel::Result<bool> {
    let name = names::normalize_identifier(name);
    Resource::query()
        .filter(Resource::deleted_at.is_null() & Resource::name.eq(name.as_str()))
        .exists()
        .await
}

/// Turn an empty description into `None` and refuse one over the length limit.
pub fn optional_description(raw: Option<String>) -> laravel::Result<Option<String>> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    if raw.len() > MAX_DESCRIPTION {
        return Err(laravel::Error::msg(format!(
            "description cannot exceed {MAX_DESCRIPTION} characters"
        )));
    }

    Ok((!raw.is_empty()).then_some(raw))
}
