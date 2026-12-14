use laravel::event::{Event, listener};

use crate::events::{
    FieldCreated, FieldDeleted, FieldUpdated, ResourceCreated, ResourceDeleted, ResourceDisabled, ResourceEnabled,
};
use crate::jobs::{ProcessResource, ProcessResourceDeleted};

#[listener]
pub async fn handle_resource_created(event: Event<ResourceCreated>) -> laravel::Result<()> {
    tracing::info!(
        id = %event.resource.id,
        name = %event.resource.name,
        "Resource created"
    );

    // Run inline: the CLI and MCP server have no queue worker, so a queued job would never create the table.
    ProcessResource {
        resource: event.resource.clone(),
    }
    .dispatch_sync()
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

    // Soft-deleted registry row may remain; the job carries a snapshot to drop the data table.
    ProcessResourceDeleted {
        id: event.resource.id,
        name: event.resource.name.clone(),
    }
    .dispatch_sync()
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

#[listener]
pub async fn handle_field_created(event: Event<FieldCreated>) {
    tracing::info!(
        id = %event.field.id,
        name = %event.field.name,
        "Field created"
    );
}

#[listener]
pub async fn handle_field_updated(event: Event<FieldUpdated>) {
    tracing::info!(
        id = %event.field.id,
        name = %event.field.name,
        "Field updated"
    );
}

#[listener]
pub async fn handle_field_deleted(event: Event<FieldDeleted>) {
    tracing::info!(
        id = %event.field.id,
        name = %event.field.name,
        "Field deleted"
    );
}
