//! OAuth provider authorization + callback endpoints.
//!
//! Not built yet — both routes delegate to the [`not_implemented`] placeholder
//! so the paths are reserved (and return a structured JSON:API 501) until the
//! real flow lands.

use axum::response::IntoResponse;

use super::not_implemented;

/// `GET /oauth/{provider}/authorize` — redirect the user to the provider.
pub(crate) async fn authorize() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `GET /oauth/{provider}/callback` — exchange the provider's code for a session.
pub(crate) async fn callback() -> impl IntoResponse {
    not_implemented::handler().await
}
