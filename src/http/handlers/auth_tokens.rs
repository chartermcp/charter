use laravel::hash;
use laravel::prelude::*;
use serde_json::json;

use crate::config::charter::Charter;
use crate::models::{User, normalize_email};
use crate::support::api::{ApiError, ApiErrors};
use crate::support::auth_gates;
use crate::support::ledger::{self, Source};
use crate::support::tokens;

#[laravel::input]
#[validate(anyone)]
pub struct IssueToken {
    pub email: Option<String>,
    pub password: Option<String>,
    pub name: Option<String>,
}

/// Exchange an email and password for an access token.
pub async fn store(request: Request) -> laravel::Result<Response> {
    if let Err(error) = auth_gates::require_password_mode() {
        return Ok(error.into_response());
    }

    let input: IssueToken = match request.parse() {
        Ok(input) => input,
        Err(_) => return Ok(ApiError::invalid_json("body must be a JSON object").into_response()),
    };

    let (Some(email), Some(password)) = (input.email, input.password) else {
        return Ok(ApiErrors::from(vec![
            ApiError::validation("required", "email", "email is required").pointer("/email"),
            ApiError::validation("required", "password", "password is required").pointer("/password"),
        ])
        .into_response());
    };

    let Some(user) = User::query()
        .filter(User::email.eq(normalize_email(&email)))
        .first()
        .await?
    else {
        hash::make(&password).await?;
        return Ok(invalid_credentials());
    };

    let Some(hash) = user.password.as_ref() else {
        return Ok(invalid_credentials());
    };

    if !hash::check(&password, hash).await {
        return Ok(invalid_credentials());
    }

    ledger::source(Source::Api);
    ledger::acting_as(&user).await?;

    token_response(&user, input.name.as_deref().unwrap_or("api")).await
}

/// Revoke the token this request authenticated with.
pub async fn destroy(request: Request) -> laravel::Result<Response> {
    let Some(raw) = request.bearer_token() else {
        return Ok(ApiError::unauthenticated("send the token as `Authorization: Bearer <token>`").into_response());
    };

    let Some(principal) = tokens::authenticate(raw).await? else {
        return Ok(ApiError::unauthenticated("token is invalid, expired or revoked").into_response());
    };

    ledger::source(Source::Api);
    tokens::revoke(principal.token_id).await?;

    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn token_response(user: &User, name: &str) -> laravel::Result<Response> {
    let ttl = laravel::config().section::<Charter>().token_ttl;
    let issued = match tokens::issue(user, name, ttl).await {
        Ok(issued) => issued,
        Err(error) => return Ok(ApiError::bad_request(error.to_string()).into_response()),
    };

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "access_token": issued.token,
            "token_type": "Bearer",
            "expires_at": issued.record.expires_at,
        })),
    )
        .into_response())
}

fn invalid_credentials() -> Response {
    ApiError::unauthenticated("email or password is incorrect").into_response()
}
