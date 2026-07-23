//! Bearer-token authentication middleware: resolves the `Authorization` header
//! to an [`AuthUser`] and injects it as a request extension.

use axum::body::Body;
use axum::extract::State;
use axum::http::Request;
use axum::middleware::Next;
use axum::response::Response;

use crate::error::ApiError;
use crate::state::AppState;

#[derive(Clone, Debug)]
pub(crate) struct AuthUser {
    pub(crate) id: String,
}

/// Resolves a bearer token to an [`AuthUser`].
///
/// TODO: replace hardcoded token with `db::auth` lookup
fn lookup_user(token: &str) -> Option<AuthUser> {
    (token == "123456").then(|| AuthUser { id: "1".to_owned() })
}

pub(crate) async fn auth_middleware(
    State(_state): State<AppState>,
    mut request: Request<Body>,
    next: Next,
) -> Result<Response, ApiError> {
    let Some(header) = request.headers().get(axum::http::header::AUTHORIZATION) else {
        return Err(ApiError::Unauthorized);
    };
    let Ok(header) = header.to_str() else {
        return Err(ApiError::Unauthorized);
    };
    let Some(token) = header.strip_prefix("Bearer ") else {
        return Err(ApiError::Unauthorized);
    };
    let Some(user) = lookup_user(token) else {
        return Err(ApiError::Unauthorized);
    };

    request.extensions_mut().insert(user);

    Ok(next.run(request).await)
}
