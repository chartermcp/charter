use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::support::api::ApiError;
use crate::support::tokens::{self, Principal};

/// Require a valid access token before the handler runs.
///
/// Hands the [`Principal`] to the handler, or answers `401`. For routes with no
/// anonymous access at all.
#[middleware]
pub async fn authenticate_token(mut request: Request, next: Next) -> laravel::Result<Response> {
    let principal = match bearer_principal(&request)
        .await?
        .and_then(|found| found.ok_or_else(missing_token))
    {
        Ok(principal) => principal,
        Err(error) => return Ok(challenge(error)),
    };

    request.extensions_mut().insert(principal);

    Ok(next.run(request).await)
}

/// Resolve the request's bearer token, if it sent one.
///
/// `None` means the request sent no token. An invalid, expired, or revoked token
/// returns a `401` error.
pub async fn bearer_principal(request: &Request) -> laravel::Result<Result<Option<Principal>, ApiError>> {
    let Some(raw) = request.bearer_token() else {
        return Ok(Ok(None));
    };

    Ok(tokens::authenticate(raw)
        .await?
        .map(Some)
        .ok_or_else(|| ApiError::unauthenticated("token is invalid, expired or revoked")))
}

/// The `401` error for a request that needs a token and sent none.
pub fn missing_token() -> ApiError {
    ApiError::unauthenticated("send a credential as `Authorization: Bearer <token>`")
}

/// The `401` a request without a usable token gets.
pub fn unauthenticated(detail: &str) -> Response {
    challenge(ApiError::unauthenticated(detail))
}

/// Render a `401` error with the `WWW-Authenticate` challenge.
pub fn challenge(error: ApiError) -> Response {
    error.into_response().with_header("www-authenticate", "Bearer")
}
