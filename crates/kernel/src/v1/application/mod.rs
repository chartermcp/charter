//! Thin application entry points for the Records bounded context.
//!
//! Live HTTP still uses [`crate::v1::ResourceService`] directly; these helpers
//! give CLI/MCP a stable named command surface without inventing per-tenant
//! aggregates.

use crate::v1::list_query::ListOptions;
use crate::v1::resource::{
    ListResult, MutationResult, ResourceService, ServiceError, ShowResult, WriteEnvelope,
};
use crate::v1::{Actor, RequestActor, ResourceContext};
use uuid::Uuid;

/// List records for a resource under the caller's scope.
pub async fn list_records(
    service: &ResourceService,
    ctx: &ResourceContext,
    actor: Option<&Actor>,
    opts: &ListOptions,
) -> Result<ListResult, ServiceError> {
    service.index(ctx, actor, opts).await
}

/// Show one record.
pub async fn get_record(
    service: &ResourceService,
    ctx: &ResourceContext,
    actor: Option<&Actor>,
    opts: &ListOptions,
    id: Uuid,
) -> Result<ShowResult, ServiceError> {
    service.show(ctx, actor, opts, id).await
}

/// Create a record.
pub async fn create_record(
    service: &ResourceService,
    ctx: &ResourceContext,
    actor: Option<&Actor>,
    body: WriteEnvelope,
) -> Result<MutationResult, ServiceError> {
    service.create(ctx, actor, body).await
}

/// Replace a record.
pub async fn replace_record(
    service: &ResourceService,
    ctx: &ResourceContext,
    actor: Option<&Actor>,
    id: Uuid,
    body: WriteEnvelope,
) -> Result<MutationResult, ServiceError> {
    service.replace(ctx, actor, id, body).await
}

/// Patch a record.
pub async fn update_record(
    service: &ResourceService,
    ctx: &ResourceContext,
    actor: Option<&Actor>,
    id: Uuid,
    body: WriteEnvelope,
) -> Result<MutationResult, ServiceError> {
    service.update(ctx, actor, id, body).await
}

/// Soft-delete a record.
pub async fn delete_record(
    service: &ResourceService,
    ctx: &ResourceContext,
    actor: Option<&Actor>,
    id: Uuid,
) -> Result<(), ServiceError> {
    service.destroy(ctx, actor, id).await
}

/// Convenience: unwrap [`RequestActor`] for the helpers above.
#[must_use]
pub const fn actor_ref(request_actor: &RequestActor) -> Option<&Actor> {
    request_actor.0.as_ref()
}
