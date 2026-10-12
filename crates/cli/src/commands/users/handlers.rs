//! Database work for `charter users`, after the arguments are complete.

use kernel::db::auth::{Accounts, CreateAccount, CreateUser, UpdateUser, UserRow, Users};
use kernel::ledger::Activity;
use kernel::types::Patch;
use kernel::validation::rules::{max_length, required_str};
use kernel::validation::{ValidationErrors, Validator};
use uuid::Uuid;

use super::errors;
use super::json::{UserDeleted, UserJson};
use crate::{output, table};

const LS_COMMAND: &str = "charter users ls";

/// A user `users create` is about to insert.
pub(super) struct NewUser {
    pub email: String,
    pub name: String,
    pub role: Option<String>,
    pub password: Option<String>,
}

/// How many rows [`list_every`] asks for at a time. [`Users::list`] always
/// takes a limit, so a full scan is a loop of pages.
const PAGE: i64 = 200;

/// Every user, for commands that summarize the whole table.
pub(crate) async fn list_every(users: &Users) -> crate::Result<Vec<UserRow>> {
    let mut offset = 0;
    let mut all = Vec::new();
    loop {
        let page = users.list(PAGE, offset).await.map_err(errors::render)?;
        let full = i64::try_from(page.len()).unwrap_or(i64::MAX) >= PAGE;
        all.extend(page);
        if !full {
            break;
        }
        offset = offset.saturating_add(PAGE);
    }
    Ok(all)
}

pub(super) async fn list(users: &Users, json: bool, limit: i64, offset: i64) -> crate::Result<()> {
    let rows = users.list(limit, offset).await.map_err(errors::render)?;
    if json {
        let payload: Vec<UserJson<'_>> = rows.iter().map(UserJson::from).collect();
        return crate::json::print(&payload);
    }
    if rows.is_empty() {
        output::status(format_args!("No users."))?;
        return Ok(());
    }
    let table_rows: Vec<Vec<String>> = rows.iter().map(list_cells).collect();
    table::render(
        &["ID", "EMAIL", "NAME", "ROLE", "OPERATOR", "STATE"],
        &table_rows,
    )
}

pub(super) async fn view(users: &Users, json: bool, who: &str) -> crate::Result<()> {
    let row = require(users, who).await?;
    if json {
        crate::json::print(&UserJson::from(&row))
    } else {
        table::key_values(&identity(&row))
    }
}

pub(super) async fn create(
    users: &Users,
    accounts: &Accounts,
    activity: &Activity,
    json: bool,
    draft: NewUser,
) -> crate::Result<()> {
    validate_identity(&draft.email, &draft.name, draft.role.as_deref()).map_err(invalid)?;
    let password_hash = draft
        .password
        .as_deref()
        .map(|p| {
            server::password::hash(p)
                .map_err(|err| crate::CliError::new(crate::Code::AuthHashFailed, err.to_string()))
        })
        .transpose()?;

    let row = users
        .create(CreateUser {
            name: draft.name,
            email: draft.email,
            // Nothing mails a confirmation for an account created by hand.
            email_verified: Some(true),
            image: None,
            role: draft.role,
        })
        .await
        .map_err(errors::render)?;
    crate::audit::user(activity, "user.created", &row).await;

    if let Some(hash) = password_hash {
        accounts
            .create(CreateAccount {
                user_id: row.id,
                account_id: row.id.to_string(),
                provider_id: "credential".to_owned(),
                password: Some(hash),
                access_token: None,
                refresh_token: None,
                id_token: None,
                access_token_expires_at: None,
                refresh_token_expires_at: None,
                scope: None,
            })
            .await
            .map_err(errors::render)?;
    }

    let credential = if draft.password.is_some() {
        "They can sign in with the password you set."
    } else {
        "They have no password, so they cannot sign in until one is set."
    };
    note(
        json,
        format_args!("Created user `{}`. {credential}", row.email),
    )?;
    if json {
        crate::json::print(&UserJson::from(&row))
    } else {
        table::record_or_id(&identity(&row), &row.id.to_string())
    }
}

pub(super) async fn update(
    users: &Users,
    activity: &Activity,
    json: bool,
    who: &str,
    name: Option<String>,
    role: Patch<String>,
) -> crate::Result<()> {
    let row = require(users, who).await?;
    if let Some(name) = &name {
        validate_identity(&row.email, name, role.as_set().map(String::as_str)).map_err(invalid)?;
    } else if let Some(role) = role.as_set() {
        validate_identity(&row.email, &row.name, Some(role)).map_err(invalid)?;
    }
    let updated = users
        .update(
            row.id,
            UpdateUser {
                name,
                role,
                ..UpdateUser::default()
            },
        )
        .await
        .map_err(errors::render)?
        .ok_or_else(|| missing(who))?;
    crate::audit::user(activity, "user.updated", &updated).await;
    note(json, format_args!("Updated `{}`.", updated.email))?;
    changed(json, &updated)
}

pub(super) async fn set_banned(
    users: &Users,
    activity: &Activity,
    json: bool,
    who: &str,
    banned: bool,
) -> crate::Result<()> {
    let row = require(users, who).await?;
    // A leftover expiry would keep `banned = true` from actually locking the
    // account, so disable clears it and the ban stays until `enable`.
    let patch = if banned {
        UpdateUser {
            banned: Patch::Set(true),
            ban_expires: Patch::Clear,
            ..UpdateUser::default()
        }
    } else {
        UpdateUser {
            banned: Patch::Set(false),
            ..UpdateUser::default()
        }
    };
    let updated = users
        .update(row.id, patch)
        .await
        .map_err(errors::render)?
        .ok_or_else(|| missing(who))?;
    crate::audit::user(activity, "user.updated", &updated).await;
    if banned {
        note(
            json,
            format_args!(
                "Disabled `{}`. Their keys stop authenticating within 60s \
                 (the auth cache TTL).",
                updated.email
            ),
        )?;
    } else {
        note(json, format_args!("Enabled `{}`.", updated.email))?;
    }
    changed(json, &updated)
}

pub(super) async fn delete(
    users: &Users,
    activity: &Activity,
    json: bool,
    who: &str,
) -> crate::Result<()> {
    let row = require(users, who).await?;
    let deleted = users.delete(row.id).await.map_err(errors::render)?;
    if !deleted {
        return Err(missing(who));
    }
    crate::audit::user(activity, "user.deleted", &row).await;
    note(
        json,
        format_args!(
            "Deleted `{}` and every key and session they owned.",
            row.email
        ),
    )?;
    if json {
        crate::json::print(&UserDeleted {
            id: row.id,
            email: &row.email,
        })?;
    }
    Ok(())
}

async fn require(users: &Users, who: &str) -> crate::Result<UserRow> {
    let row = if let Ok(id) = Uuid::parse_str(who) {
        users.get(id).await.map_err(errors::render)?
    } else {
        users.find_by_email(who).await.map_err(errors::render)?
    };
    row.ok_or_else(|| missing(who))
}

fn missing(who: &str) -> crate::CliError {
    crate::CliError::not_found(format!("no user `{who}`"), LS_COMMAND)
}

fn changed(json: bool, row: &UserRow) -> crate::Result<()> {
    if json {
        crate::json::print(&UserJson::from(row))
    } else {
        table::record_if_tty(&identity(row))
    }
}

fn list_cells(row: &UserRow) -> Vec<String> {
    vec![
        row.id.to_string(),
        row.email.clone(),
        row.name.clone(),
        row.role.clone().unwrap_or_else(|| "—".to_owned()),
        yes_no(row.is_admin()),
        state_label(row.is_actively_banned()),
    ]
}

fn identity(row: &UserRow) -> Vec<(&'static str, String)> {
    vec![
        ("id", row.id.to_string()),
        ("email", row.email.clone()),
        ("name", row.name.clone()),
        ("role", row.role.clone().unwrap_or_else(|| "—".to_owned())),
        ("operator", yes_no(row.is_admin())),
        ("state", state_label(row.is_actively_banned())),
    ]
}

fn yes_no(yes: bool) -> String {
    (if yes { "yes" } else { "no" }).to_owned()
}

fn state_label(banned: bool) -> String {
    (if banned { "disabled" } else { "active" }).to_owned()
}

fn validate_identity(email: &str, name: &str, role: Option<&str>) -> Result<(), ValidationErrors> {
    let mut v = Validator::new();
    v.check("email", &email, |s| required_str(s))
        .check("email", &email, |s| kernel::validation::rules::email(s))
        .check("name", &name, |s| required_str(s))
        .check("name", &name, |s| {
            max_length(s, kernel::registry::rules::SHORT_TEXT_MAX)
        });
    if let Some(role) = role {
        v.check("role", &role, |s| required_str(s))
            .check("role", &role, |s| {
                max_length(s, kernel::registry::rules::SHORT_TEXT_MAX)
            });
    }
    v.finish()
}

fn invalid(errors: ValidationErrors) -> crate::CliError {
    crate::CliError::new(crate::Code::RegistryInvalid, "invalid user").with_fields(errors.errors)
}

fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_name_is_refused() {
        let err = validate_identity("jane@example.com", "  ", None).expect_err("blank name");
        assert!(err.errors.iter().any(|error| error.field == "name"));
    }

    #[test]
    fn an_email_without_a_domain_is_refused() {
        let err = validate_identity("jane", "Jane", None).expect_err("email");
        assert!(err.errors.iter().any(|error| error.field == "email"));
    }
}
