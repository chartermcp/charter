//! `GET /api/admin/whoami` — the signed-in operator's own record.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::handlers::admin::principal::{AdminPrincipal, AdminRejection};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    principal: AdminPrincipal,
) -> Result<impl IntoResponse, AdminRejection> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "whoami", "admin", async {
        // Includes the external identity, so an operator can tell which
        // credential they are actually holding.
        let attrs = json!({
            "email": principal.admin.email,
            "name": principal.admin.name,
            "issuer": principal.claims.iss,
            "subject": principal.claims.sub,
        });

        let doc: Document<Value> = Document::new(resource("admin", principal.admin.id, attrs));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}
