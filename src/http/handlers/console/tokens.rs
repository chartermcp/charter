use std::collections::HashMap;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;

use crate::models::{AccessToken, User};
use crate::support::{auth_gates, tokens};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TokenRow {
    id: Uuid,
    name: String,
    user_id: Uuid,
    user_name: String,
    user_email: String,
    expires_at: String,
    revoked_at: Option<String>,
    created_at: String,
    status: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UserOption {
    id: Uuid,
    name: String,
    email: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct IssueTokenInput {
    #[validate(required)]
    pub user_id: Uuid,
    #[validate(required)]
    pub name: String,
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
}

pub async fn index() -> laravel::Result<Page> {
    let (all_users, all_tokens) = tokio::try_join!(
        User::query().order_by(User::name).get(),
        AccessToken::query().order_by(AccessToken::created_at.desc()).get(),
    )?;

    let mut user_map: HashMap<Uuid, (&str, &str)> = HashMap::with_capacity(all_users.len());
    for user in &all_users {
        user_map.insert(user.id, (user.name.as_str(), user.email.as_str()));
    }

    let rows = all_tokens
        .into_iter()
        .map(|token| {
            let (user_name, user_email) = user_map
                .get(&token.user_id)
                .map(|(name, email)| (String::from(*name), String::from(*email)))
                .unwrap_or_else(|| (String::from("Unknown"), String::from("—")));

            let status = if token.revoked_at.is_some() {
                "revoked"
            } else if token.expires_at.is_past() {
                "expired"
            } else {
                "active"
            };

            TokenRow {
                id: token.id,
                name: token.name,
                user_id: token.user_id,
                user_name,
                user_email,
                expires_at: token.expires_at.to_string(),
                revoked_at: token.revoked_at.map(|ts| ts.to_string()),
                created_at: token.created_at.to_string(),
                status,
            }
        })
        .collect::<Vec<_>>();

    let user_options = all_users
        .into_iter()
        .map(|user| UserOption {
            id: user.id,
            name: user.name,
            email: user.email,
        })
        .collect::<Vec<_>>();

    let default_ttl = auth_gates::charter().token_ttl;

    Ok(inertia::render(
        "console/tokens/Index",
        props! {
            tokens => rows,
            users => user_options,
            defaultTtl => default_ttl,
        },
    ))
}

pub async fn store(Valid(input): Valid<IssueTokenInput>) -> laravel::Result<Redirect> {
    let Some(user) = User::query().filter(User::id.eq(input.user_id)).first().await? else {
        invalid!(user_id => "Selected user does not exist.");
    };

    let ttl = input
        .ttl_seconds
        .filter(|seconds| *seconds > 0)
        .unwrap_or_else(|| auth_gates::charter().token_ttl);

    let issued = match tokens::issue(&user, &input.name, ttl).await {
        Ok(issued) => issued,
        Err(error) => invalid!(name => error.to_string()),
    };

    inertia::flash(
        "toast",
        format!("Issued API token `{}` for {}.", issued.record.name, user.email),
    )?;
    inertia::flash("issuedToken", issued.token)?;

    Ok(Redirect::to("/console/tokens"))
}

pub async fn destroy(Params(id): Params<Uuid>) -> laravel::Result<Redirect> {
    let revoked = tokens::revoke(id).await?;
    inertia::flash("toast", format!("Revoked API token `{}`.", revoked.name))?;

    Ok(Redirect::to("/console/tokens"))
}
