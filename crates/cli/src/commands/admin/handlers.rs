use crate::prompt::Select;
use kernel::db::auth::{
    Accounts, ApiKeys, CreateAccount, CreateApiKey, CreateUser, UpdateUser, UserRow, Users,
};
use kernel::ledger::Activity;
use server::{password, tokens};

use super::json::{AdminCreated, AdminListItem};
use super::{KeyCommand, LS_COMMAND, Partial};
use crate::commands::keys;
use crate::{interactive, output};

/// Data-plane role given to a freshly created operator, matching what
/// `charter dev` seeds. Control-plane access comes from `admin_since` alone.
const ADMIN_ROLE: &str = "admin";

#[expect(clippy::too_many_arguments)] // activity rides along with the existing create arguments
pub(super) async fn handle_create(
    users: &Users,
    accounts: &Accounts,
    api_keys: &ApiKeys,
    activity: &Activity,
    json: bool,
    given: Partial,
    password: Option<&str>,
) -> crate::Result<()> {
    // `argon2::password_hash::Error` is `no_std` and so doesn't
    // implement `std::error::Error`; carry its message across.
    let password_hash = password
        .map(|p| {
            password::hash(p)
                .map_err(|err| crate::CliError::new(crate::Code::AuthHashFailed, err.to_string()))
        })
        .transpose()?;

    let (email, name) = match given.complete() {
        Ok(both) => both,
        Err(given) if interactive::available(json) => {
            let (mut reader, mut writer) = interactive::streams();
            given.prompt(&mut reader, &mut writer)?
        }
        Err(given) => return Err(interactive::missing(given.missing_arg(), json)),
    };

    let user = users
        .create(CreateUser {
            name,
            email,
            // Nothing mails an operator the CLI just created by hand.
            email_verified: Some(true),
            image: None,
            role: Some(ADMIN_ROLE.to_owned()),
        })
        .await
        .map_err(crate::CliError::from)?;
    crate::audit::user(activity, "user.created", &user).await;

    // Their own creation time, so this needs no clock of its own.
    let admin = users
        .set_admin_since(user.id, Some(user.created_at))
        .await
        .map_err(crate::CliError::from)?
        .unwrap_or(user);
    crate::audit::admin(activity, "admin.granted", &admin).await;

    let has_password = password_hash.is_some();
    if let Some(hash) = password_hash {
        accounts
            .create(CreateAccount {
                user_id: admin.id,
                account_id: admin.id.to_string(),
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
            .map_err(crate::CliError::from)?;
    }

    let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
    let key = api_keys
        .create(CreateApiKey {
            user_id: admin.id,
            name: Some("Admin key".to_owned()),
            token_prefix: tokens::key_prefix_hint(&plaintext, 6),
            token_hash: tokens::hash_api_key(&plaintext),
            expires_at: None,
        })
        .await
        .map_err(crate::CliError::from)?;
    crate::audit::api_key(activity, "api_key.created", &key).await;

    note(
        json,
        format_args!("Created admin `{}` ({}).", admin.email, admin.id),
    )?;
    let credential = if has_password {
        "They can sign in with the password you set, and hold the API key below."
    } else {
        "They have no password, so the API key below is their only credential."
    };
    // Status to stderr, key to stdout, so `... | pbcopy` gets only the key.
    note(
        json,
        format_args!("{credential} Copy it now — only its hash is stored."),
    )?;
    if json {
        crate::json::print(&AdminCreated {
            id: admin.id,
            email: &admin.email,
            name: &admin.name,
            admin_since: serde_json::json!(admin.admin_since),
            key: &plaintext,
        })
    } else {
        output::result(format_args!("{plaintext}"))
    }
}

pub(super) async fn handle_list(users: &Users, json: bool) -> crate::Result<()> {
    let rows = users.list_admins().await.map_err(crate::CliError::from)?;
    if json {
        let payload: Vec<AdminListItem<'_>> = rows.iter().map(AdminListItem::from).collect();
        return crate::json::print(&payload);
    }
    if rows.is_empty() {
        output::status(format_args!(
            "No admins. Create one with `charter admin create`."
        ))?;
        return Ok(());
    }
    for row in rows {
        output::result(format_args!(
            "{}\t{}\t{}\t{}",
            row.id,
            row.email,
            row.name,
            granted_at(&row)
        ))?;
    }
    Ok(())
}

/// Idempotent: an admin already marked keeps their original grant time.
pub(super) async fn handle_grant(
    users: &Users,
    activity: &Activity,
    json: bool,
    email: &str,
) -> crate::Result<()> {
    let user = keys::require_user(users, email, LS_COMMAND).await?;
    let granted = if user.is_admin() {
        note(
            json,
            format_args!(
                "`{email}` has been an admin since {}; nothing changed.",
                granted_at(&user)
            ),
        )?;
        user
    } else {
        // The grant time comes from the database: an empty update returns the
        // row with `updated_at` set to `now()`, so the CLI needs no clock.
        let touched = users
            .update(user.id, UpdateUser::default())
            .await
            .map_err(crate::CliError::from)?
            .unwrap_or(user);
        let granted = users
            .set_admin_since(touched.id, Some(touched.updated_at))
            .await
            .map_err(crate::CliError::from)?
            .unwrap_or(touched);
        crate::audit::admin(activity, "admin.granted", &granted).await;
        note(
            json,
            format_args!("Granted `{email}` control-plane access, effective immediately."),
        )?;
        granted
    };
    if json {
        crate::json::print(&AdminListItem::from(&granted))?;
    }
    Ok(())
}

pub(super) async fn handle_revoke(
    users: &Users,
    activity: &Activity,
    json: bool,
    email: &str,
) -> crate::Result<()> {
    let user = keys::require_user(users, email, LS_COMMAND).await?;
    let was_admin = user.is_admin();
    let revoked = users
        .set_admin_since(user.id, None)
        .await
        .map_err(crate::CliError::from)?
        .unwrap_or(user);
    if was_admin {
        crate::audit::admin(activity, "admin.revoked", &revoked).await;
    }
    note(
        json,
        format_args!(
            "Revoked `{email}`'s control-plane access, effective immediately. Their account \
             and API keys still work on the data plane."
        ),
    )?;
    if json {
        crate::json::print(&AdminListItem::from(&revoked))?;
    }
    Ok(())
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
            let email = resolve_admin_email(users, email.as_deref(), json).await?;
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
            keys::handle_key_revoke(api_keys, activity, json, *id, "charter admin key ls").await
        }
    }
}

/// The admin a key belongs to: given on the command line, or picked from the
/// admins that exist. A lookup failure falls back to typing one, leaving
/// `require_user` to report the real problem.
async fn resolve_admin_email(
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
        .list_admins()
        .await
        .map(|rows| rows.into_iter().map(|row: UserRow| row.email).collect())
        .unwrap_or_default();

    let (mut reader, mut writer) = interactive::streams();
    if emails.is_empty() {
        return interactive::ask(
            interactive::identifier("Admin email"),
            &mut reader,
            &mut writer,
        );
    }
    interactive::select(
        Select::new("Admin", emails).default(0),
        interactive::Menus::detect(),
        &mut reader,
        &mut writer,
    )
}

/// The grant time as an RFC3339 string; empty when the mark is unset.
fn granted_at(row: &UserRow) -> String {
    row.admin_since
        .map_or_else(String::new, |at| at.to_rfc3339())
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}
