//! `charter service-account` — create machine identities and their keys.
//!
//! CLI-only: over the API, this would let a privileged user issue themselves a
//! credential that outlives their own account.

mod handlers;
mod json;

use std::io::{BufRead, Write};
use std::sync::Arc;

use db::Database;
use db::auth::{ApiKeys, CreateServiceAccount, ServiceAccounts};

use crate::interactive;
use handlers::{handle_create, handle_delete, handle_key, handle_list, handle_set_disabled};

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter service-account create
  charter service-account create --name ci --role agent
  charter service-account ls
  charter service-account ls --json
  charter service-account key create --name ci
  charter service-account disable --name ci
  charter service-account delete --name ci --yes
  charter service-account key revoke --id 00000000-0000-0000-0000-000000000000 --yes";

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
    /// stdin isn't a terminal, or under `--json`, a missing one is an error
    /// instead — a script must never be answered by a prompt.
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
    ///
    /// Refused without --yes. Irreversible: the account and every key it
    /// owns go together.
    Delete {
        #[arg(long)]
        name: String,

        /// Confirm the deletion without prompting
        #[arg(long)]
        yes: bool,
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
    ///
    /// Refused without --yes. Irreversible: the key cannot authenticate
    /// again once deleted.
    Revoke {
        #[arg(long)]
        id: uuid::Uuid,

        /// Confirm the revocation without prompting
        #[arg(long)]
        yes: bool,
    },
}

impl ServiceAccountArgs {
    /// Everything checked before a database connection is opened, so a usage
    /// error or a refusal costs nothing.
    fn preflight(&self, json: bool) -> crate::Result<()> {
        // Checked before any DB work, mirroring `resources delete`: never
        // prompts, so this is safe for scripts and agents.
        match &self.command {
            ServiceAccountCommand::Delete { yes, .. } if !*yes => {
                return Err(crate::CliError::new(
                    crate::Code::ArgsConfirmationRequired,
                    "`service-account delete` permanently removes the service account; every \
                     key it owns cascades with it",
                )
                .with_step("Re-run with `--yes` to confirm."));
            }
            ServiceAccountCommand::Key {
                command: KeyCommand::Revoke { yes, .. },
            } if !*yes => {
                return Err(crate::CliError::new(
                    crate::Code::ArgsConfirmationRequired,
                    "`service-account key revoke` permanently deletes the key",
                )
                .with_step("Re-run with `--yes` to confirm."));
            }
            ServiceAccountCommand::Create { .. }
            | ServiceAccountCommand::List
            | ServiceAccountCommand::Disable { .. }
            | ServiceAccountCommand::Enable { .. }
            | ServiceAccountCommand::Delete { .. }
            | ServiceAccountCommand::Key { .. } => {}
        }

        if !interactive::available(json)
            && let Some(arg) = self.command.missing_arg()
        {
            return Err(interactive::missing(arg, json));
        }

        Ok(())
    }

    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        self.preflight(ctx.json)?;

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
                    handle_create(
                        &accounts,
                        ctx.json,
                        name.clone(),
                        role.clone(),
                        description.clone(),
                    )
                    .await
                }

                ServiceAccountCommand::List => handle_list(&accounts, ctx.json).await,

                ServiceAccountCommand::Disable { name } => {
                    handle_set_disabled(&accounts, ctx.json, name, true).await
                }

                ServiceAccountCommand::Enable { name } => {
                    handle_set_disabled(&accounts, ctx.json, name, false).await
                }

                ServiceAccountCommand::Delete { name, .. } => {
                    handle_delete(&accounts, ctx.json, name).await
                }

                ServiceAccountCommand::Key { command } => {
                    handle_key(&accounts, &keys, ctx.json, command).await
                }
            }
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

#[cfg(test)]
mod parse;
