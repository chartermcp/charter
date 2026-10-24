//! `GET /api/admin/whoami` — the signed-in operator's own record.

use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kernel::validation::{Document, resource};
use serde_json::{Value, json};

use crate::http::JsonApiRespond;
use crate::services::control_plane::Operator;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    Extension(operator): Extension<Operator>,
) -> impl IntoResponse {
    // `with_resource_span` wants a fallible body; the gate already decided, so
    // there is nothing left here that can fail.
    let scope = state.telemetry().resource_span("whoami", "admin");
    scope
        .run(async move {
            let attrs = json!({
                "email": operator.email,
                "name": operator.name,
            });
            let doc: Document<Value> = Document::new(resource("admin", operator.user_id, attrs));
            doc.into_response_with(StatusCode::OK)
        })
        .await
}
