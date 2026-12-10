use laravel::event::{Event, listener};

use crate::events::{ResourceCreated, ResourceDeleted, ResourceDisabled, ResourceEnabled};
use crate::jobs::{ProcessResource, ProcessResourceDeleted};

#[listener]
pub async fn handle_resource_created(event: Event<ResourceCreated>) -> laravel::Result<()> {
    tracing::info!(
        id = %event.resource.id,
        name = %event.resource.name,
        "Resource created"
    );

    ProcessResource {
        resource: event.resource.clone(),
    }
    .dispatch()
    .await?;

    Ok(())
}

#[listener]
pub async fn handle_resource_deleted(event: Event<ResourceDeleted>) -> laravel::Result<()> {
    tracing::info!(
        id = %event.resource.id,
        name = %event.resource.name,
        "Resource deleted"
    );

    // The row is already gone, so the job carries a snapshot instead of a model field.
    ProcessResourceDeleted {
        id: event.resource.id,
        name: event.resource.name.clone(),
    }
    .dispatch()
    .await?;

    Ok(())
}

#[listener]
pub async fn handle_resource_enabled(event: Event<ResourceEnabled>) {
    tracing::info!(
        id = %event.resource.id,
        name = %event.resource.name,
        "Resource enabled"
    );
}

#[listener]
pub async fn handle_resource_disabled(event: Event<ResourceDisabled>) {
    tracing::info!(
        id = %event.resource.id,
        name = %event.resource.name,
        "Resource disabled"
    );
}
