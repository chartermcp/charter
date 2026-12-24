//! Access-token issue and revoke endpoints under `/api/token` and `/api/auth/token`.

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

    if let Some(response) = reject_non_json_write(&request) {
        return Ok(response);
    }

    let input: IssueToken = match request.parse() {
        Ok(input) => input,
        Err(_) => return Ok(ApiError::invalid_json("body must be a JSON object").into_response()),
    };

    let mut errors = Vec::new();
    if input.email.is_none() {
        errors.push(ApiError::validation("required", "email", "email is required").pointer("/email"));
    }
    if input.password.is_none() {
        errors.push(ApiError::validation("required", "password", "password is required").pointer("/password"));
    }
    if !errors.is_empty() {
        return Ok(ApiErrors::from(errors).into_response());
    }

    let email = input.email.expect("BUG: email is present after required-field checks");
    let password = input
        .password
        .expect("BUG: password is present after required-field checks");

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

fn reject_non_json_write(request: &Request) -> Option<Response> {
    let has_body = request.content().is_some_and(|body| !body.is_empty());
    if !has_body || is_json_content_type(request) {
        return None;
    }

    Some(ApiError::unsupported_media_type("Content-Type must be application/json").into_response())
}

fn is_json_content_type(request: &Request) -> bool {
    let Some(content_type) = request.header("content-type") else {
        return false;
    };
    let media_type = content_type.split(';').next().unwrap_or(content_type).trim();

    media_type.eq_ignore_ascii_case("application/json") || media_type.to_ascii_lowercase().ends_with("+json")
}
