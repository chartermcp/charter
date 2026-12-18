use std::time::Duration;

use laravel::auth::Authenticated;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::ledger as ledger_action;
use crate::actions::users::{self, UserChanges};
use crate::models::{AccessToken, LedgerFilter, User};
use crate::support::{auth_gates, tokens};

const EXPIRING_SOON: Duration = Duration::from_secs(7 * 86_400);

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum TokenStatus {
    Active,
    Expiring,
    Expired,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProfileDto {
    id: Uuid,
    name: String,
    email: String,
    email_verified: bool,
    provider: Option<String>,
    provider_id: Option<String>,
    has_password: bool,
    roles: Vec<String>,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProfileTokenRow {
    id: Uuid,
    name: String,
    status: TokenStatus,
    is_active: bool,
    created_at: String,
    expires_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProfileActivityRow {
    id: Uuid,
    action: String,
    object_label: String,
    source: String,
    summary: String,
    occurred_at: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateProfileInput {
    #[validate(required, max_length(255))]
    pub name: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdatePasswordInput {
    #[validate(required)]
    pub current_password: Password,
    #[validate(required)]
    pub password: Password,
}

#[laravel::input]
#[validate(authenticated)]
pub struct IssuePersonalTokenInput {
    #[validate(required, max_length(100))]
    pub name: String,
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
}

pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let charter = auth_gates::charter();
    let ledger_filter = LedgerFilter {
        actor: Some(user.id.to_string()),
        ..LedgerFilter::default()
    };

    let (live_roles, user_tokens, ledger_page) = tokio::try_join!(
        user.live_roles(),
        AccessToken::query()
            .filter(AccessToken::user_id.eq(user.id) & AccessToken::revoked_at.is_null())
            .order_by(AccessToken::created_at.desc())
            .get(),
        ledger_action::list(ledger_filter.condition(), 5, false),
    )?;

    let roles = live_roles.into_iter().map(|role| role.name).collect::<Vec<_>>();
    let expiring_cutoff = laravel::now().timestamp().saturating_add(EXPIRING_SOON)?;

    let tokens = user_tokens
        .into_iter()
        .map(|token| {
            let is_active = !token.expires_at.is_past();
            let status = if !is_active {
                TokenStatus::Expired
            } else if token.expires_at <= expiring_cutoff {
                TokenStatus::Expiring
            } else {
                TokenStatus::Active
            };

            ProfileTokenRow {
                id: token.id,
                name: token.name,
                status,
                is_active,
                created_at: token.created_at.to_string(),
                expires_at: token.expires_at.to_string(),
            }
        })
        .collect::<Vec<_>>();

    let recent_activity = ledger_page
        .entries
        .into_iter()
        .map(|entry| ProfileActivityRow {
            id: entry.id,
            object_label: entry.object_label(),
            source: entry.source(),
            summary: entry.summary(),
            action: entry.action,
            occurred_at: entry.occurred_at.to_string(),
        })
        .collect::<Vec<_>>();

    let profile = ProfileDto {
        id: user.id,
        name: user.name,
        email: user.email,
        email_verified: user.email_verified_at.is_some(),
        provider: user.provider.map(|provider| provider.to_string()),
        provider_id: user.provider_id,
        has_password: user.password.is_some(),
        roles,
        created_at: user.created_at.to_string(),
        updated_at: user.updated_at.to_string(),
    };

    Ok(inertia::render(
        "console/profile/Show",
        props! {
            profile => profile,
            authMode => charter.auth_mode()?.as_str(),
            tokens => tokens,
            recentActivity => recent_activity,
            defaultTtl => charter.token_ttl,
        },
    ))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<UpdateProfileInput>,
) -> laravel::Result<Redirect> {
    if let Err(error) = users::update(
        user.id,
        UserChanges {
            name: Some(input.name),
            email: Some(input.email),
            ..UserChanges::default()
        },
    )
    .await
    {
        let message = error.to_string();
        if message.starts_with("Name ") {
            invalid!(name => message);
        }
        invalid!(email => message);
    }

    inertia::flash("toast", "Profile updated.")?;

    Ok(Redirect::to("/console/profile"))
}

pub async fn update_password(
    Authenticated(mut user): Authenticated<User>,
    Valid(input): Valid<UpdatePasswordInput>,
) -> laravel::Result<Redirect> {
    if !auth_gates::charter().allows_password_auth()? {
        inertia::flash("error", "Password sign-in is disabled for this workspace.")?;
        return Ok(Redirect::to("/console/profile"));
    }

    if let Err(error) =
        users::change_password(&mut user, input.current_password.as_str(), input.password.as_str()).await
    {
        let message = error.to_string();
        if message.contains("incorrect") || message.contains("no password") {
            invalid!(current_password => message);
        }
        invalid!(password => message);
    }

    inertia::flash("toast", "Password updated.")?;

    Ok(Redirect::to("/console/profile"))
}

pub async fn store_token(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<IssuePersonalTokenInput>,
) -> laravel::Result<Redirect> {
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
        format!(
            "Issued API token `{}`. Copy it now — it will not be shown again.",
            issued.record.name
        ),
    )?;
    inertia::flash("issuedToken", issued.token)?;
    inertia::flash("issuedTokenName", issued.record.name)?;

    Ok(Redirect::to("/console/profile"))
}

pub async fn destroy_token(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<Uuid>,
) -> laravel::Result<Redirect> {
    let token = AccessToken::query()
        .filter(AccessToken::id.eq(id) & AccessToken::user_id.eq(user.id))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    tokens::revoke(token.id).await?;
    inertia::flash("toast", format!("Revoked API token `{}`.", token.name))?;

    Ok(Redirect::to("/console/profile"))
}
