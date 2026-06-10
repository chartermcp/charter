//! Auth surface endpoints (`/api/auth/*`).
//!
//! Not built yet — every route delegates to the [`not_implemented`] placeholder
//! so the paths and methods are reserved (and return a structured JSON:API 501)
//! until the real handlers land.

use axum::response::IntoResponse;

use super::not_implemented;

/// `POST /api/auth/sign-up/email` — register a new user with email + password.
pub(crate) async fn signup() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `POST /api/auth/sign-in/email` — authenticate with email + password.
pub(crate) async fn signin() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `POST /api/auth/sign-out` — end the current session.
pub(crate) async fn signout() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `GET /api/auth/get-session` — return the current session, if any.
pub(crate) async fn session() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `POST /api/auth/change-password` — rotate the current user's password.
pub(crate) async fn change_password() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `POST /api/auth/api-key` — mint a new API key for the current user.
pub(crate) async fn create_api_key() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `GET /api/auth/api-key` — list the current user's API keys.
pub(crate) async fn list_api_keys() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `DELETE /api/auth/api-key/{id}` — revoke an API key by id.
pub(crate) async fn revoke_api_key() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `GET /api/auth/whoami` — describe the authenticated principal.
pub(crate) async fn whoami() -> impl IntoResponse {
    not_implemented::handler().await
}

/// `POST /api/auth/token` — exchange credentials for a bearer token.
pub(crate) async fn token() -> impl IntoResponse {
    not_implemented::handler().await
}
