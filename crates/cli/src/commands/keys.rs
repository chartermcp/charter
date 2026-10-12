//! API-key create/list/revoke, shared by every command group whose subject
//! owns keys, so a key is minted and printed the same way whoever holds it.

use chrono::{DateTime, Utc};
use kernel::db::auth::{ApiKeys, CreateApiKey, UserRow, Users};
use kernel::ledger::Activity;
use serde::Serialize;
use server::tokens;
use uuid::Uuid;

use crate::output;

/// `--json` shape for `key create`. The plaintext is here because this is the
/// only time it exists anywhere.
#[derive(Serialize)]
struct KeyCreated<'a> {
    id: Uuid,
    email: &'a str,
    name: Option<&'a str>,
    key: &'a str,
}

/// `--json` shape for `key ls`. Omits `token_hash`.
#[derive(Serialize)]
struct KeyListItem<'a> {
    id: Uuid,
    token_prefix: &'a str,
    name: Option<&'a str>,
    enabled: bool,
}

/// `--json` shape for `key revoke`.
#[derive(Serialize)]
struct KeyRevoked {
    id: Uuid,
}

/// Look up a key owner by email, turning "no such user" into a clear error
/// rather than a silent no-op. `ls_command` is what the caller offers as the
/// way to see which emails exist.
pub(crate) async fn require_user(
    users: &Users,
    email: &str,
    ls_command: &str,
) -> crate::Result<UserRow> {
    users
        .find_by_email(email)
        .await
        .map_err(crate::CliError::from)?
        .ok_or_else(|| {
            crate::CliError::not_found(format!("no user with email `{email}`"), ls_command)
        })
}

pub(crate) fn parse_rfc3339(s: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| format!("not an RFC 3339 timestamp: {e}"))
}

/// Mint a key for `email`. Prints the plaintext once; only its hash is stored.
#[expect(clippy::too_many_arguments)] // last arg is optional expiry added onto the existing mint path
pub(crate) async fn handle_key_create(
    users: &Users,
    keys: &ApiKeys,
    activity: &Activity,
    json: bool,
    email: &str,
    ls_command: &str,
    label: Option<&str>,
    expires_at: Option<DateTime<Utc>>,
) -> crate::Result<()> {
    let user = require_user(users, email, ls_command).await?;
    let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);

    let row = keys
        .create(CreateApiKey {
            user_id: user.id,
            name: label.map(str::to_owned),
            token_prefix: tokens::key_prefix_hint(&plaintext, 6),
            token_hash: tokens::hash_api_key(&plaintext),
            expires_at,
        })
        .await
        .map_err(crate::CliError::from)?;
    crate::audit::api_key(activity, "api_key.created", &row).await;

    // Status to stderr, key to stdout, so `... | pbcopy` gets only the key.
    note(
        json,
        format_args!(
            "Created key for `{}`. Copy it now — only its hash is stored.",
            user.email
        ),
    )?;
    if json {
        crate::json::print(&KeyCreated {
            id: row.id,
            email: &user.email,
            name: row.name.as_deref(),
            key: &plaintext,
        })
    } else {
        output::result(format_args!("{plaintext}"))
    }
}

/// List the keys owned by `email`. Never shows key material.
pub(crate) async fn handle_key_list(
    users: &Users,
    keys: &ApiKeys,
    json: bool,
    email: &str,
    ls_command: &str,
) -> crate::Result<()> {
    let user = require_user(users, email, ls_command).await?;
    let rows = keys
        .list_for_user(user.id)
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
        output::status(format_args!("No keys for `{email}`."))?;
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

/// Permanently delete one key by id.
pub(crate) async fn handle_key_revoke(
    keys: &ApiKeys,
    activity: &Activity,
    json: bool,
    id: Uuid,
    ls_command: &str,
) -> crate::Result<()> {
    let deleted = keys.delete(id).await.map_err(crate::CliError::from)?;
    if !deleted {
        return Err(crate::CliError::not_found(
            format!("no key with id {id}"),
            ls_command,
        ));
    }
    crate::audit::api_key_id(activity, id).await;
    note(
        json,
        format_args!("Revoked key {id}. It stops authenticating within 60s (the auth cache TTL)."),
    )?;
    if json {
        crate::json::print(&KeyRevoked { id })?;
    }
    Ok(())
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn key_list_item_omits_the_token_hash() {
        let item = KeyListItem {
            id: Uuid::nil(),
            token_prefix: "chr_ab",
            name: Some("deploy"),
            enabled: true,
        };

        let value = serde_json::to_value(&item).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["enabled", "id", "name", "token_prefix"]);
        assert!(
            object.get("token_hash").is_none() && object.get("tokenHash").is_none(),
            "the hash must not appear in a key listing, got: {value}"
        );
    }

    #[test]
    fn key_created_carries_the_plaintext_once() {
        let created = KeyCreated {
            id: Uuid::nil(),
            email: "ci@example.com",
            name: Some("deploy"),
            key: "chr_secret",
        };

        let value = serde_json::to_value(&created).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["email", "id", "key", "name"]);
        assert_eq!(object["key"], json!("chr_secret"));
        assert!(object.get("token_hash").is_none());
    }

    #[test]
    fn key_revoked_has_exactly_id() {
        let revoked = KeyRevoked { id: Uuid::nil() };

        let value = serde_json::to_value(&revoked).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["id"]);
    }
}
