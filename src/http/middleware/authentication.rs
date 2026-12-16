use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::support::api::ApiError;
use crate::support::tokens;

/// Requires a valid access token and hands its [`Principal`](tokens::Principal) to the handler,
/// answering `401` otherwise. For routes with no anonymous access at all.
#[middleware]
pub async fn authenticate_token(mut request: Request, next: Next) -> laravel::Result<Response> {
    let Some(raw) = request.bearer_token() else {
        return Ok(unauthenticated("send a credential as `Authorization: Bearer <token>`"));
    };

    let Some(principal) = tokens::authenticate(raw).await? else {
        return Ok(unauthenticated("token is invalid, expired or revoked"));
    };

    request.extensions_mut().insert(principal);

    Ok(next.run(request).await)
}

/// The `401` a request without a usable token gets.
pub fn unauthenticated(detail: &str) -> Response {
    ApiError::unauthenticated(detail)
        .into_response()
        .with_header("www-authenticate", "Bearer")
}
