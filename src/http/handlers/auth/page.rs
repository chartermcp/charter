use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::models::{AccessToken, User};
use crate::support::auth_gates;

#[derive(Serialize)]
struct TokenProp {
    id: String,
    name: String,
    status: &'static str,
    expires_at: String,
    created_at: String,
}

pub async fn render(user: &User, issued_token: Option<String>) -> laravel::Result<Page> {
    let charter = auth_gates::charter();
    let roles = user
        .live_roles()
        .await?
        .into_iter()
        .map(|role| role.name)
        .collect::<Vec<_>>();

    let tokens = user_tokens(user.id).await?;

    Ok(inertia::render(
        "account/Show",
        props! {
            user => props! {
                id => user.id,
                name => user.name.clone(),
                email => user.email.clone(),
                provider => user.provider.as_ref().map(ToString::to_string),
                hasPassword => user.password.is_some(),
                roles => roles,
            },
            authMode => charter.auth_mode()?.as_str(),
            allowSignup => charter.allows_signup(),
            issuedToken => issued_token,
            tokens => tokens,
        },
    ))
}

async fn user_tokens(user_id: laravel::str::Uuid) -> laravel::Result<Vec<TokenProp>> {
    let tokens = AccessToken::query()
        .filter(AccessToken::user_id.eq(user_id) & AccessToken::revoked_at.is_null())
        .order_by(AccessToken::created_at.desc())
        .get()
        .await?;

    Ok(tokens
        .into_iter()
        .map(|token| {
            let status = if token.is_live() { "active" } else { "expired" };
            TokenProp {
                id: token.id.to_string(),
                name: token.name,
                status,
                expires_at: token.expires_at.format("%Y-%m-%d %H:%M UTC"),
                created_at: token.created_at.format("%Y-%m-%d %H:%M UTC"),
            }
        })
        .collect())
}
