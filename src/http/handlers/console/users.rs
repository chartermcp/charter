use std::str::FromStr;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::{roles, users};
use crate::http::handlers::auth::form_error;
use crate::models::{AccessToken, Role, User};
use crate::support::{auth_gates, tokens};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UserRow {
    id: Uuid,
    name: String,
    email: String,
    email_verified: bool,
    provider: Option<String>,
    roles: Vec<String>,
    active_tokens: u64,
    status: &'static str,
    created_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RoleOption {
    id: Uuid,
    name: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct StoreUserInput {
    #[validate(required)]
    pub name: String,
    #[validate(required, email)]
    pub email: String,
    #[validate(required)]
    pub password: String,
    #[serde(default)]
    pub role_ids: Vec<Uuid>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateUserInput {
    #[validate(required)]
    pub name: String,
    #[validate(required, email)]
    pub email: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub role_ids: Vec<Uuid>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct BulkUsersInput {
    #[validate(required)]
    pub action: String,
    #[serde(default)]
    pub user_ids: Vec<Uuid>,
    #[serde(default)]
    pub role_id: Option<Uuid>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BulkAction {
    AssignRole,
    RevokeRole,
    RevokeTokens,
}

impl FromStr for BulkAction {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "assign_role" => Ok(Self::AssignRole),
            "revoke_role" => Ok(Self::RevokeRole),
            "revoke_tokens" => Ok(Self::RevokeTokens),
            _ => Err(()),
        }
    }
}

pub async fn index() -> laravel::Result<Page> {
    let (all_users, all_roles) = tokio::try_join!(
        User::query()
            .with(User::eager_live_roles())
            .with_count_where(User::access_tokens, AccessToken::active())
            .order_by(User::name)
            .get(),
        Role::all_live(),
    )?;

    let mut rows = Vec::with_capacity(all_users.len());
    for user in all_users {
        let user_roles = user.roles.iter().map(|role| role.name.clone()).collect::<Vec<_>>();
        let email_verified = user.email_verified_at.is_some();
        let active_tokens = user.access_tokens.count();
        let status = if email_verified { "active" } else { "invited" };

        rows.push(UserRow {
            id: user.id,
            name: user.name,
            email: user.email,
            email_verified,
            provider: user.provider.map(|provider| provider.to_string()),
            roles: user_roles,
            active_tokens,
            status,
            created_at: user.created_at.to_string(),
        });
    }

    let role_options = all_roles
        .into_iter()
        .map(|role| RoleOption {
            id: role.id,
            name: role.name,
        })
        .collect::<Vec<_>>();

    Ok(inertia::render(
        "console/users/Index",
        props! {
            users => rows,
            roles => role_options,
            adminRole => auth_gates::charter().admin_role,
        },
    ))
}

pub async fn store(Valid(input): Valid<StoreUserInput>) -> laravel::Result<Redirect> {
    let mut selected_roles = Vec::with_capacity(input.role_ids.len());
    for role_id in input.role_ids {
        selected_roles.push(Role::find_live_or_fail(role_id).await?);
    }

    let created = users::create(&input.name, &input.email, &input.password, &selected_roles)
        .await
        .map_err(form_error)?;

    inertia::flash("toast", format!("Created user `{}`.", created.email))?;

    Ok(Redirect::to("/console/users"))
}

pub async fn update(Params(id): Params<Uuid>, Valid(input): Valid<UpdateUserInput>) -> laravel::Result<Redirect> {
    let password = input.password.filter(|value| !value.is_empty());

    let updated = users::update(
        id,
        users::UserChanges {
            name: Some(input.name),
            email: Some(input.email),
            password,
            roles: Some(input.role_ids),
        },
    )
    .await
    .map_err(form_error)?;

    inertia::flash("toast", format!("Updated user `{}`.", updated.email))?;

    Ok(Redirect::to("/console/users"))
}

pub async fn bulk(Valid(input): Valid<BulkUsersInput>) -> laravel::Result<Redirect> {
    if input.user_ids.is_empty() {
        inertia::flash("error", "Select at least one user first.")?;
        return Ok(Redirect::to("/console/users"));
    }

    let Ok(action) = input.action.parse::<BulkAction>() else {
        invalid!(action => format!("Unsupported bulk action `{}`.", input.action));
    };

    match action {
        BulkAction::AssignRole => {
            let Some(role_id) = input.role_id else {
                invalid!(role_id => "Pick a role to assign.");
            };
            let role = Role::find_live_or_fail(role_id).await?;
            let mut count = 0_usize;
            for user_id in input.user_ids {
                if let Some(user) = User::query().filter(User::id.eq(user_id)).first().await?
                    && roles::assign(&role, &user).await?
                {
                    count += 1;
                }
            }
            inertia::flash("toast", format!("Assigned `{}` to {count} user(s).", role.name))?;
        }
        BulkAction::RevokeRole => {
            let Some(role_id) = input.role_id else {
                invalid!(role_id => "Pick a role to revoke.");
            };
            let role = Role::find_live_or_fail(role_id).await?;
            let mut count = 0_usize;
            for user_id in input.user_ids {
                if let Some(user) = User::query().filter(User::id.eq(user_id)).first().await?
                    && roles::revoke(&role, &user).await?
                {
                    count += 1;
                }
            }
            inertia::flash("toast", format!("Removed `{}` from {count} user(s).", role.name))?;
        }
        BulkAction::RevokeTokens => {
            let mut revoked_count = 0_usize;
            for user_id in input.user_ids {
                let token_ids = AccessToken::query()
                    .filter(AccessToken::user_id.eq(user_id) & AccessToken::active())
                    .pluck(AccessToken::id)
                    .await?;
                for id in token_ids {
                    tokens::revoke(id).await?;
                    revoked_count += 1;
                }
            }
            inertia::flash("toast", format!("Revoked {revoked_count} active token(s)."))?;
        }
    }

    Ok(Redirect::to("/console/users"))
}
