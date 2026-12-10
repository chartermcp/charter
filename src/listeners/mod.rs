use laravel::event::{Event, listener};

use crate::events::{ResourceCreated, ResourceDeleted};
use crate::jobs::{ProcessResource, ProcessResourceDeleted};

#[listener]
pub async fn handle_resource_created(event: Event<ResourceCreated>) {
    tracing::debug!(id = ?event.id, "Resource created");

    let _ = ProcessResource { resource_id: event.id }.dispatch().await;
}

#[listener]
pub async fn handle_resource_deleted(event: Event<ResourceDeleted>) {
    tracing::debug!(id = ?event.id, "Resource deleted");

    let _ = ProcessResourceDeleted { resource_id: event.id }.dispatch().await;
}
