use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use db::Resources;
use validation::ErrorDocument;

use crate::AppState;

/// Reject `/v1/{resource}` requests whose `resource` name has no matching row
/// in `resources`. Returns a JSON:API 404 so clients get a consistent
/// envelope.
pub(crate) async fn require_resource_exists(
    State(state): State<AppState>,
    Path(resource): Path<String>,
    req: Request,
    next: Next,
) -> Response {
    let resources = Resources::new(state.client.pool().clone());
    match resources.exists_by_name(&resource).await {
        Ok(true) => next.run(req).await,
        Ok(false) => ErrorDocument::single(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "Not Found",
            format!("resource `{resource}` does not exist"),
        )
        .into_response_with(StatusCode::NOT_FOUND),
        Err(err) => {
            tracing::error!(error = %err, resource = %resource, "resource existence probe failed");
            ErrorDocument::single(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal Server Error",
                "failed to verify resource",
            )
            .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}
