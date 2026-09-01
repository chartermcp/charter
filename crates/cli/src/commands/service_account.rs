//! `charter service-account` — create machine identities and their keys.
//!
//! CLI-only: over the API, this would let a privileged user issue themselves a
//! credential that outlives their own account.

use std::io::{BufRead, Write};
use std::sync::Arc;

use db::Database;
use db::auth::{ApiKeyOwner, ApiKeys, CreateApiKey, CreateServiceAccount, ServiceAccounts};
use prompt::Select;
use server::tokens;

use crate::{interactive, output};

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter service-account create
  charter service-account create --name ci --role agent
  charter service-account ls
  charter service-account key create --name ci
  charter service-account disable --name ci";

/// Manage service accounts and their API keys
///
/// A service account is a non-human identity that owns API keys. Unlike a
/// user's key, it has no owner whose departure revokes it, which is what makes
/// it the right credential for CI and other automation.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ServiceAccountArgs {
    #[command(subcommand)]
    command: ServiceAccountCommand,
}

#[derive(clap::Subcommand, Debug)]
enum ServiceAccountCommand {
    /// Create a service account
    ///
    /// Omit `--name` or `--role` on a terminal and this asks for them; when
    /// stdin isn't a terminal, a missing one is an error instead.
    Create {
        /// Unique name, e.g. `ci`; omit it to be prompted
        #[arg(long)]
        name: Option<String>,
        /// Role matched against the permissions table, e.g. `agent`
        ///
        /// Omit it to be prompted.
        #[arg(long)]
        role: Option<String>,
        /// Optional human description
        #[arg(long)]
        description: Option<String>,
    },
    /// List every service account
    #[command(name = "ls", alias = "list")]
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
        /// Service account name; omit it to pick from a list
        #[arg(long)]
        name: Option<String>,
        /// Optional label for the key
        #[arg(long)]
        label: Option<String>,
    },
    /// List a service account's keys (never shows key material)
    #[command(name = "ls", alias = "list")]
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
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> crate::Result<()> {
        // Checked before any DB work: a usage error shouldn't have to wait on a
        // database connection. Only reachable when nothing can be asked, i.e.
        // off a terminal.
        if !interactive::available(false)
            && let Some(arg) = self.command.missing_arg()
        {
            return Err(interactive::missing(arg, false));
        }

        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
            let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool));
            let accounts = ServiceAccounts::new(Arc::clone(&db));
            let keys = ApiKeys::new(db);

            match &self.command {
                ServiceAccountCommand::Create {
                    name,
                    role,
                    description,
                } => {
                    let given = Partial {
                        name: name.clone(),
                        role: role.clone(),
                        description: description.clone(),
                    };
                    let input = match given.complete() {
                        Ok(input) => input,
                        Err(given) if interactive::available(false) => {
                            let (mut reader, mut writer) = interactive::streams();
                            given.prompt(&mut reader, &mut writer)?
                        }
                        Err(given) => return Err(interactive::missing(given.missing_arg(), false)),
                    };
                    let row = accounts
                        .create(input)
                        .await
                        .map_err(crate::CliError::from)?;
                    output::status(format_args!(
                        "Created service account `{}` with role `{}`",
                        row.name, row.role
                    ))?;
                    output::result(format_args!("{}", row.id))?;
                }

                ServiceAccountCommand::List => {
                    let rows = accounts.list().await.map_err(crate::CliError::from)?;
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
                        .map_err(crate::CliError::from)?;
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
                        .map_err(crate::CliError::from)?;
                    output::status(format_args!("Enabled `{name}`."))?;
                }

                ServiceAccountCommand::Delete { name } => {
                    let row = require_account(&accounts, name).await?;
                    accounts
                        .delete(row.id)
                        .await
                        .map_err(crate::CliError::from)?;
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

impl ServiceAccountCommand {
    /// The first `create` argument that wasn't given, for the pre-flight guard.
    fn missing_arg(&self) -> Option<&'static str> {
        match self {
            Self::Create {
                name,
                role,
                description,
            } => Partial {
                name: name.clone(),
                role: role.clone(),
                description: description.clone(),
            }
            .complete()
            .err()
            .map(|given| given.missing_arg()),
            Self::Key {
                command: KeyCommand::Create { name: None, .. },
            } => Some("--name"),
            Self::List
            | Self::Disable { .. }
            | Self::Enable { .. }
            | Self::Delete { .. }
            | Self::Key { .. } => None,
        }
    }
}

/// The `service-account create` values the wizard can supply, as parsed.
#[derive(Debug, Default)]
struct Partial {
    name: Option<String>,
    role: Option<String>,
    description: Option<String>,
}

impl Partial {
    /// `Ok` when the command line gave a name and a role, so nothing needs
    /// asking; `Err(self)` hands the partial back to prompt on.
    fn complete(self) -> Result<CreateServiceAccount, Self> {
        let (Some(name), Some(role)) = (self.name.as_deref(), self.role.as_deref()) else {
            return Err(self);
        };
        Ok(CreateServiceAccount {
            name: name.to_owned(),
            role: role.to_owned(),
            description: self.description,
        })
    }

    const fn missing_arg(&self) -> &'static str {
        if self.name.is_none() {
            "--name"
        } else {
            "--role"
        }
    }

    fn prompt(
        self,
        reader: &mut dyn BufRead,
        writer: &mut dyn Write,
    ) -> crate::Result<CreateServiceAccount> {
        let name = match self.name {
            Some(given) => given,
            None => interactive::ask(
                interactive::identifier("Service account name"),
                reader,
                writer,
            )?,
        };
        let role = match self.role {
            Some(given) => given,
            None => interactive::ask(interactive::identifier("Role"), reader, writer)?,
        };
        let description = match self.description {
            Some(given) => Some(given),
            None => interactive::optional_text("Description", reader, writer)?,
        };
        Ok(CreateServiceAccount {
            name,
            role,
            description,
        })
    }
}

/// The account a key belongs to: given on the command line, or picked from the
/// accounts that exist. A lookup failure falls back to typing one, leaving
/// `require_account` to report the real problem.
async fn resolve_account_name(
    accounts: &ServiceAccounts,
    given: Option<&str>,
) -> crate::Result<String> {
    if let Some(given) = given {
        return Ok(given.to_owned());
    }
    if !interactive::available(false) {
        return Err(interactive::missing("--name", false));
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

async fn handle_key(
    accounts: &ServiceAccounts,
    keys: &ApiKeys,
    command: &KeyCommand,
) -> crate::Result<()> {
    match command {
        KeyCommand::Create { name, label } => {
            let name = resolve_account_name(accounts, name.as_deref()).await?;
            let account = require_account(accounts, &name).await?;
            let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);

            keys.create(CreateApiKey {
                owner: ApiKeyOwner::ServiceAccount(account.id),
                name: label.clone(),
                token_prefix: tokens::key_prefix_hint(&plaintext, 6),
                token_hash: tokens::hash_api_key(&plaintext),
                expires_at: None,
            })
            .await
            .map_err(crate::CliError::from)?;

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
                .map_err(crate::CliError::from)?;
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
            let deleted = keys.delete(*id).await.map_err(crate::CliError::from)?;
            if deleted {
                output::status(format_args!(
                    "Revoked key {id}. It stops authenticating within 60s (the auth cache TTL)."
                ))?;
            } else {
                return Err(crate::CliError::not_found(
                    format!("no key with id {id}"),
                    "charter service-account key ls",
                ));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Standalone parser to exercise the derive without the whole `charter`
    /// command tree in the way.
    #[derive(clap::Parser, Debug)]
    struct OnlyServiceAccount {
        #[command(flatten)]
        args: ServiceAccountArgs,
    }

    fn parse(argv: &[&str]) -> ServiceAccountArgs {
        <OnlyServiceAccount as clap::Parser>::try_parse_from(argv)
            .expect("parse")
            .args
    }

    #[test]
    fn the_derive_is_well_formed() {
        <ServiceAccountArgs as clap::Args>::augment_args(clap::Command::new("service-account"))
            .debug_assert();
    }

    #[test]
    fn ls_is_the_canonical_name_for_list() {
        assert!(matches!(
            parse(&["service-account", "ls"]).command,
            ServiceAccountCommand::List
        ));
    }

    #[test]
    fn list_still_works_as_an_alias_for_ls() {
        assert!(matches!(
            parse(&["service-account", "list"]).command,
            ServiceAccountCommand::List
        ));
    }

    /// The nested `key` group has its own `List`, renamed separately.
    #[test]
    fn key_ls_is_the_canonical_name_and_list_is_its_alias() {
        for argv in [
            ["service-account", "key", "ls", "--name", "ci"],
            ["service-account", "key", "list", "--name", "ci"],
        ] {
            assert!(matches!(
                parse(&argv).command,
                ServiceAccountCommand::Key {
                    command: KeyCommand::List { name },
                } if name == "ci"
            ));
        }
    }
}
