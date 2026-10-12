use crate::prompt::Select;
use kernel::db::auth::{ApiKeys, UpdateUser, UserRow, Users};
use kernel::ledger::Activity;
use kernel::types::Patch;

use super::json::{AccountDeleted, AccountJson};
use super::{KeyCommand, LS_COMMAND, Partial};
use crate::commands::keys;
use crate::{interactive, output};

pub(super) async fn handle_create(
    users: &Users,
    activity: &Activity,
    json: bool,
    email: Option<String>,
    name: Option<String>,
    role: Option<String>,
) -> crate::Result<()> {
    let given = Partial { email, name, role };
    let input = match given.complete() {
        Ok(input) => input,
        Err(given) if interactive::available(json) => {
            let (mut reader, mut writer) = interactive::streams();
            given.prompt(&mut reader, &mut writer)?
        }
        Err(given) => return Err(interactive::missing(given.missing_arg(), json)),
    };
    let row = users.create(input).await.map_err(crate::CliError::from)?;
    crate::audit::user(activity, "user.created", &row).await;
    note(
        json,
        format_args!(
            "Created service account `{}` with role `{}`. It has no password, so it can \
             only act through an API key.",
            row.email,
            row.role.as_deref().unwrap_or("none")
        ),
    )?;
    if json {
        crate::json::print(&AccountJson::from(&row))
    } else {
        output::result(format_args!("{}", row.id))
    }
}

pub(super) async fn handle_list(users: &Users, json: bool) -> crate::Result<()> {
    let rows = users
        .list_without_credentials()
        .await
        .map_err(crate::CliError::from)?;
    if json {
        let payload: Vec<AccountJson<'_>> = rows.iter().map(AccountJson::from).collect();
        return crate::json::print(&payload);
    }
    if rows.is_empty() {
        output::status(format_args!("No service accounts."))?;
        return Ok(());
    }
    for row in rows {
        let state = if row.is_actively_banned() {
            "disabled"
        } else {
            "enabled"
        };
        output::result(format_args!(
            "{}\t{}\t{}\t{}\t{}",
            row.id,
            row.email,
            row.name,
            row.role.as_deref().unwrap_or(""),
            state
        ))?;
    }
    Ok(())
}

/// Disable by banning: the ban check the data plane already runs on every
/// request is what stops the account's keys, so there is no second switch.
pub(super) async fn handle_set_banned(
    users: &Users,
    activity: &Activity,
    json: bool,
    email: &str,
    banned: bool,
) -> crate::Result<()> {
    let row = keys::require_user(users, email, LS_COMMAND).await?;
    let updated = users
        .update(
            row.id,
            UpdateUser {
                banned: Patch::Set(banned),
                ..Default::default()
            },
        )
        .await
        .map_err(crate::CliError::from)?
        .unwrap_or(row);
    crate::audit::user(activity, "user.updated", &updated).await;

    if banned {
        note(
            json,
            format_args!(
                "Disabled `{email}`. Its keys stop authenticating within 60s \
                 (the auth cache TTL)."
            ),
        )?;
    } else {
        note(json, format_args!("Enabled `{email}`."))?;
    }
    if json {
        crate::json::print(&AccountJson::from(&updated))?;
    }
    Ok(())
}

pub(super) async fn handle_delete(
    users: &Users,
    activity: &Activity,
    json: bool,
    email: &str,
) -> crate::Result<()> {
    let row = keys::require_user(users, email, LS_COMMAND).await?;
    let removed = users.delete(row.id).await.map_err(crate::CliError::from)?;
    if removed {
        crate::audit::user(activity, "user.deleted", &row).await;
    }
    note(json, format_args!("Deleted `{email}` and all of its keys."))?;
    if json {
        crate::json::print(&AccountDeleted {
            id: row.id,
            email: &row.email,
        })?;
    }
    Ok(())
}

/// The account a key belongs to: given on the command line, or picked from the
/// accounts that exist. A lookup failure falls back to typing one, leaving
/// `require_user` to report the real problem.
async fn resolve_account_email(
    users: &Users,
    given: Option<&str>,
    json: bool,
) -> crate::Result<String> {
    if let Some(given) = given {
        return Ok(given.to_owned());
    }
    if !interactive::available(json) {
        return Err(interactive::missing("--email", json));
    }

    let emails: Vec<String> = users
        .list_without_credentials()
        .await
        .map(|rows| rows.into_iter().map(|row: UserRow| row.email).collect())
        .unwrap_or_default();

    let (mut reader, mut writer) = interactive::streams();
    if emails.is_empty() {
        return interactive::ask(
            interactive::identifier("Service account email"),
            &mut reader,
            &mut writer,
        );
    }
    interactive::select(
        Select::new("Service account", emails).default(0),
        interactive::Menus::detect(),
        &mut reader,
        &mut writer,
    )
}

pub(super) async fn handle_key(
    users: &Users,
    api_keys: &ApiKeys,
    activity: &Activity,
    json: bool,
    command: &KeyCommand,
) -> crate::Result<()> {
    match command {
        KeyCommand::Create {
            email,
            label,
            expires_at,
        } => {
            let email = resolve_account_email(users, email.as_deref(), json).await?;
            keys::handle_key_create(
                users,
                api_keys,
                activity,
                json,
                &email,
                LS_COMMAND,
                label.as_deref(),
                *expires_at,
            )
            .await
        }
        KeyCommand::List { email } => {
            keys::handle_key_list(users, api_keys, json, email, LS_COMMAND).await
        }
        KeyCommand::Revoke { id, .. } => {
            keys::handle_key_revoke(
                api_keys,
                activity,
                json,
                *id,
                "charter service-account key ls",
            )
            .await
        }
    }
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}
