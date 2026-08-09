//! `charter service-account` — create machine identities and their keys.
//!
//! CLI-only: over the API, this would let a privileged user issue themselves a
//! credential that outlives their own account.

use std::sync::Arc;

use db::Database;
use db::auth::{ApiKeyOwner, ApiKeys, CreateApiKey, CreateServiceAccount, ServiceAccounts};
use server::tokens;

use crate::output;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter service-account create --name ci --role agent
  charter service-account list
  charter service-account key create --name ci
  charter service-account disable --name ci";

/// Manage service accounts and their API keys
///
/// A service account is a non-human identity that owns API keys. Unlike a
/// user's key, it has no owner whose departure revokes it, which is what makes
/// it the right credential for CI and other automation.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ServiceAccountArgs {
    #[command(subcommand)]
    command: ServiceAccountCommand,
}

#[derive(clap::Subcommand, Debug)]
enum ServiceAccountCommand {
    /// Create a service account
    Create {
        /// Unique name, e.g. `ci`
        #[arg(long)]
        name: String,
        /// Role matched against the permissions table, e.g. `agent`
        #[arg(long)]
        role: String,
        /// Optional human description
        #[arg(long)]
        description: Option<String>,
    },
    /// List every service account
    List,
    /// Stop a service account's keys from authenticating, reversibly
    Disable {
        #[arg(long)]
        name: String,
    },
    /// Re-enable a disabled service account
    Enable {
        #[arg(long)]
        name: String,
    },
    /// Delete a service account and, by cascade, every key it owns
    Delete {
        #[arg(long)]
        name: String,
    },
    /// Manage a service account's API keys
    Key {
        #[command(subcommand)]
        command: KeyCommand,
    },
}

#[derive(clap::Subcommand, Debug)]
enum KeyCommand {
    /// Mint a key. The plaintext is printed once and never stored.
    Create {
        /// Service account name
        #[arg(long)]
        name: String,
        /// Optional label for the key
        #[arg(long)]
        label: Option<String>,
    },
    /// List a service account's keys (never shows key material)
    List {
        #[arg(long)]
        name: String,
    },
    /// Permanently delete one key by id
    Revoke {
        #[arg(long)]
        id: uuid::Uuid,
    },
}

impl ServiceAccountArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;
            let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool));
            let accounts = ServiceAccounts::new(Arc::clone(&db));
            let keys = ApiKeys::new(db);

            match &self.command {
                ServiceAccountCommand::Create {
                    name,
                    role,
                    description,
                } => {
                    let row = accounts
                        .create(CreateServiceAccount {
                            name: name.clone(),
                            description: description.clone(),
                            role: role.clone(),
                        })
                        .await
                        .map_err(std::io::Error::other)?;
                    output::status(format_args!(
                        "Created service account `{}` with role `{}`",
                        row.name, row.role
                    ))?;
                    output::result(format_args!("{}", row.id))?;
                }

                ServiceAccountCommand::List => {
                    let rows = accounts.list().await.map_err(std::io::Error::other)?;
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
                }

                ServiceAccountCommand::Disable { name } => {
                    let row = require_account(&accounts, name).await?;
                    accounts
                        .set_disabled(row.id, true)
                        .await
                        .map_err(std::io::Error::other)?;
                    output::status(format_args!(
                        "Disabled `{name}`. Its keys stop authenticating within 60s \
                         (the auth cache TTL)."
                    ))?;
                }

                ServiceAccountCommand::Enable { name } => {
                    let row = require_account(&accounts, name).await?;
                    accounts
                        .set_disabled(row.id, false)
                        .await
                        .map_err(std::io::Error::other)?;
                    output::status(format_args!("Enabled `{name}`."))?;
                }

                ServiceAccountCommand::Delete { name } => {
                    let row = require_account(&accounts, name).await?;
                    accounts
                        .delete(row.id)
                        .await
                        .map_err(std::io::Error::other)?;
                    output::status(format_args!("Deleted `{name}` and all of its keys."))?;
                }

                ServiceAccountCommand::Key { command } => {
                    handle_key(&accounts, &keys, command).await?;
                }
            }

            Ok(())
        })
    }
}

async fn handle_key(
    accounts: &ServiceAccounts,
    keys: &ApiKeys,
    command: &KeyCommand,
) -> std::io::Result<()> {
    match command {
        KeyCommand::Create { name, label } => {
            let account = require_account(accounts, name).await?;
            let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);

            keys.create(CreateApiKey {
                owner: ApiKeyOwner::ServiceAccount(account.id),
                name: label.clone(),
                token_prefix: tokens::key_prefix_hint(&plaintext, 6),
                token_hash: tokens::hash_api_key(&plaintext),
                expires_at: None,
            })
            .await
            .map_err(std::io::Error::other)?;

            // Status to stderr, key to stdout, so `... | pbcopy` gets only the
            // key. This is the only time the plaintext exists anywhere.
            output::status(format_args!(
                "Created key for `{name}`. Copy it now — only its hash is stored."
            ))?;
            output::result(format_args!("{plaintext}"))?;
        }

        KeyCommand::List { name } => {
            let account = require_account(accounts, name).await?;
            let rows = keys
                .list_for_service_account(account.id)
                .await
                .map_err(std::io::Error::other)?;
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
        }

        KeyCommand::Revoke { id } => {
            let deleted = keys.delete(*id).await.map_err(std::io::Error::other)?;
            if deleted {
                output::status(format_args!(
                    "Revoked key {id}. It stops authenticating within 60s (the auth cache TTL)."
                ))?;
            } else {
                return Err(std::io::Error::other(format!("no key with id {id}")));
            }
        }
    }
    Ok(())
}

/// Look up by name, turning "no such account" into a clear CLI error rather
/// than a silent no-op.
async fn require_account(
    accounts: &ServiceAccounts,
    name: &str,
) -> std::io::Result<db::auth::ServiceAccountRow> {
    accounts
        .find_by_name(name)
        .await
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::Error::other(format!("no service account named `{name}`")))
}
