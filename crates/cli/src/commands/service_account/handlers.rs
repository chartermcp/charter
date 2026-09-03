use db::auth::{ApiKeyOwner, ApiKeys, CreateApiKey, ServiceAccounts};
use prompt::Select;
use server::tokens;

use super::json::{AccountDeleted, AccountJson, KeyCreated, KeyListItem, KeyRevoked};
use super::{KeyCommand, Partial};
use crate::{interactive, output};

pub(super) async fn handle_create(
    accounts: &ServiceAccounts,
    json: bool,
    name: Option<String>,
    role: Option<String>,
    description: Option<String>,
) -> crate::Result<()> {
    let given = Partial {
        name,
        role,
        description,
    };
    let input = match given.complete() {
        Ok(input) => input,
        Err(given) if interactive::available(json) => {
            let (mut reader, mut writer) = interactive::streams();
            given.prompt(&mut reader, &mut writer)?
        }
        Err(given) => return Err(interactive::missing(given.missing_arg(), json)),
    };
    let row = accounts
        .create(input)
        .await
        .map_err(crate::CliError::from)?;
    note(
        json,
        format_args!(
            "Created service account `{}` with role `{}`",
            row.name, row.role
        ),
    )?;
    if json {
        crate::json::print(&AccountJson::from(&row))
    } else {
        output::result(format_args!("{}", row.id))
    }
}

pub(super) async fn handle_list(accounts: &ServiceAccounts, json: bool) -> crate::Result<()> {
    let rows = accounts.list().await.map_err(crate::CliError::from)?;
    if json {
        let payload: Vec<AccountJson<'_>> = rows.iter().map(AccountJson::from).collect();
        return crate::json::print(&payload);
    }
    if rows.is_empty() {
        output::status(format_args!("No service accounts."))?;
        return Ok(());
    }
    for row in rows {
        let state = if row.disabled { "disabled" } else { "enabled" };
        output::result(format_args!(
            "{}\t{}\t{}\t{}",
            row.id, row.name, row.role, state
        ))?;
    }
    Ok(())
}

pub(super) async fn handle_set_disabled(
    accounts: &ServiceAccounts,
    json: bool,
    name: &str,
    disabled: bool,
) -> crate::Result<()> {
    let row = require_account(accounts, name).await?;
    accounts
        .set_disabled(row.id, disabled)
        .await
        .map_err(crate::CliError::from)?;
    if disabled {
        note(
            json,
            format_args!(
                "Disabled `{name}`. Its keys stop authenticating within 60s \
                 (the auth cache TTL)."
            ),
        )?;
    } else {
        note(json, format_args!("Enabled `{name}`."))?;
    }
    if json {
        crate::json::print(&AccountJson {
            id: row.id,
            name: &row.name,
            description: row.description.as_deref(),
            role: &row.role,
            disabled,
        })?;
    }
    Ok(())
}

pub(super) async fn handle_delete(
    accounts: &ServiceAccounts,
    json: bool,
    name: &str,
) -> crate::Result<()> {
    let row = require_account(accounts, name).await?;
    accounts
        .delete(row.id)
        .await
        .map_err(crate::CliError::from)?;
    note(json, format_args!("Deleted `{name}` and all of its keys."))?;
    if json {
        crate::json::print(&AccountDeleted {
            id: row.id,
            name: &row.name,
        })?;
    }
    Ok(())
}

/// The account a key belongs to: given on the command line, or picked from the
/// accounts that exist. A lookup failure falls back to typing one, leaving
/// `require_account` to report the real problem.
async fn resolve_account_name(
    accounts: &ServiceAccounts,
    given: Option<&str>,
    json: bool,
) -> crate::Result<String> {
    if let Some(given) = given {
        return Ok(given.to_owned());
    }
    if !interactive::available(json) {
        return Err(interactive::missing("--name", json));
    }

    let names: Vec<String> = accounts
        .list()
        .await
        .map(|rows| rows.into_iter().map(|row| row.name).collect())
        .unwrap_or_default();

    let (mut reader, mut writer) = interactive::streams();
    if names.is_empty() {
        return interactive::ask(
            interactive::identifier("Service account name"),
            &mut reader,
            &mut writer,
        );
    }
    interactive::select(
        Select::new("Service account", names).default(0),
        interactive::Menus::detect(),
        &mut reader,
        &mut writer,
    )
}

pub(super) async fn handle_key(
    accounts: &ServiceAccounts,
    keys: &ApiKeys,
    json: bool,
    command: &KeyCommand,
) -> crate::Result<()> {
    match command {
        KeyCommand::Create { name, label } => {
            handle_key_create(accounts, keys, json, name.as_deref(), label.as_deref()).await
        }
        KeyCommand::List { name } => handle_key_list(accounts, keys, json, name).await,
        KeyCommand::Revoke { id, .. } => handle_key_revoke(keys, json, *id).await,
    }
}

async fn handle_key_create(
    accounts: &ServiceAccounts,
    keys: &ApiKeys,
    json: bool,
    name: Option<&str>,
    label: Option<&str>,
) -> crate::Result<()> {
    let name = resolve_account_name(accounts, name, json).await?;
    let account = require_account(accounts, &name).await?;
    let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);

    let row = keys
        .create(CreateApiKey {
            owner: ApiKeyOwner::ServiceAccount(account.id),
            name: label.map(str::to_owned),
            token_prefix: tokens::key_prefix_hint(&plaintext, 6),
            token_hash: tokens::hash_api_key(&plaintext),
            expires_at: None,
        })
        .await
        .map_err(crate::CliError::from)?;

    // Status to stderr, key to stdout, so `... | pbcopy` gets only the
    // key. This is the only time the plaintext exists anywhere.
    note(
        json,
        format_args!("Created key for `{name}`. Copy it now — only its hash is stored."),
    )?;
    if json {
        crate::json::print(&KeyCreated {
            id: row.id,
            account: &name,
            name: row.name.as_deref(),
            key: &plaintext,
        })
    } else {
        output::result(format_args!("{plaintext}"))
    }
}

async fn handle_key_list(
    accounts: &ServiceAccounts,
    keys: &ApiKeys,
    json: bool,
    name: &str,
) -> crate::Result<()> {
    let account = require_account(accounts, name).await?;
    let rows = keys
        .list_for_service_account(account.id)
        .await
        .map_err(crate::CliError::from)?;
    if json {
        let payload: Vec<KeyListItem<'_>> = rows
            .iter()
            .map(|row| KeyListItem {
                id: row.id,
                token_prefix: &row.token_prefix,
                name: row.name.as_deref(),
                enabled: row.enabled,
            })
            .collect();
        return crate::json::print(&payload);
    }
    if rows.is_empty() {
        output::status(format_args!("No keys for `{name}`."))?;
        return Ok(());
    }
    for row in rows {
        let state = if row.enabled { "enabled" } else { "disabled" };
        output::result(format_args!(
            "{}\t{}…\t{}\t{}",
            row.id,
            row.token_prefix,
            row.name.unwrap_or_default(),
            state
        ))?;
    }
    Ok(())
}

async fn handle_key_revoke(keys: &ApiKeys, json: bool, id: uuid::Uuid) -> crate::Result<()> {
    let deleted = keys.delete(id).await.map_err(crate::CliError::from)?;
    if !deleted {
        return Err(crate::CliError::not_found(
            format!("no key with id {id}"),
            "charter service-account key ls",
        ));
    }
    note(
        json,
        format_args!("Revoked key {id}. It stops authenticating within 60s (the auth cache TTL)."),
    )?;
    if json {
        crate::json::print(&KeyRevoked { id })?;
    }
    Ok(())
}

/// Look up by name, turning "no such account" into a clear CLI error rather
/// than a silent no-op.
async fn require_account(
    accounts: &ServiceAccounts,
    name: &str,
) -> crate::Result<db::auth::ServiceAccountRow> {
    accounts
        .find_by_name(name)
        .await
        .map_err(crate::CliError::from)?
        .ok_or_else(|| {
            crate::CliError::not_found(
                format!("no service account named `{name}`"),
                "charter service-account ls",
            )
        })
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}
