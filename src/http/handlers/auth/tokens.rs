use laravel::auth::Authenticated;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::ValidRequest;
use serde_json::json;

use crate::config::charter::Charter;
use crate::http::handlers::auth::page;
use crate::models::{AccessToken, User};
use crate::support::ledger::{self, Source};
use crate::support::tokens;

#[laravel::input]
#[validate(anyone)]
pub struct CreateToken {
    #[serde(default = "default_token_name")]
    #[validate(required, max_length(100))]
    name: String,
}

fn default_token_name() -> String {
    String::from("api")
}

/// Issue a token and re-render the account page with the token shown once.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    form: ValidRequest<CreateToken>,
) -> laravel::Result<Response> {
    ledger::source(Source::Api);
    ledger::acting_as(&user).await?;

    let issued = issue_for_user(&user, &form.name).await?;

    Ok(page::render(&user, Some(issued.token))
        .await?
        .flash("status", "API token created. Copy it now — it will not be shown again.")
        .into_response())
}

/// Issue a token and return it as JSON (for clients with a Web session after SSO).
pub async fn store_json(
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Response> {
    let input: CreateToken = request.parse().unwrap_or(CreateToken {
        name: default_token_name(),
    });

    ledger::source(Source::Api);
    ledger::acting_as(&user).await?;

    let issued = issue_for_user(&user, &input.name).await?;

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

/// Revoke one of the signed-in user's tokens.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<Uuid>,
) -> laravel::Result<Redirect> {
    let token = AccessToken::query()
        .filter(AccessToken::id.eq(id) & AccessToken::user_id.eq(user.id))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    ledger::source(Source::Api);
    ledger::acting_as(&user).await?;

    tokens::revoke(token.id).await?;

    Ok(redirect!(super::home::show).with("status", format!("Token `{}` revoked.", token.name)))
}

async fn issue_for_user(user: &User, name: &str) -> laravel::Result<tokens::IssuedToken> {
    let ttl = laravel::config().section::<Charter>().token_ttl;
    tokens::issue(user, name, ttl).await
}
