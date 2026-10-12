//! `charter service-account` — create machine identities and their keys.
//!
//! A service account is an ordinary user row with no credential row behind it,
//! so it can hold API keys but can never sign in. CLI-only: over the API, this
//! would let a privileged user issue themselves a credential that outlives
//! their own account.

mod handlers;
mod json;

use std::io::{BufRead, Write};
use std::sync::Arc;

use crate::prompt::Ask;
use kernel::db::auth::{ApiKeys, CreateUser, Users};

use crate::interactive;
use handlers::{handle_create, handle_delete, handle_key, handle_list, handle_set_banned};

/// What `require_user` offers when an email doesn't resolve.
const LS_COMMAND: &str = "charter service-account ls";

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter service-account create
  charter service-account create --email ci@example.com --name ci --role agent
  charter service-account ls
  charter service-account ls --json
  charter service-account key create --email ci@example.com
  charter service-account disable --email ci@example.com
  charter service-account delete --email ci@example.com --yes
  charter service-account key revoke --id 00000000-0000-0000-0000-000000000000 --yes";

/// Manage service accounts and their API keys
///
/// A service account is a user with no password or session, so it owns API
/// keys without an owner whose departure revokes them — the right credential
/// for CI and other automation.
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
    /// Omit any of `--email`, `--name`, or `--role` on a terminal and this asks
    /// for it; when stdin isn't a terminal, or under `--json`, a missing one is
    /// an error instead — a script must never be answered by a prompt.
    Create {
        /// Address that identifies the account, e.g. `ci@example.com`
        ///
        /// Omit it to be prompted. Nothing is ever sent to it: it is how every
        /// other subcommand names this account.
        #[arg(long)]
        email: Option<String>,
        /// Display name, e.g. `ci`; omit it to be prompted
        #[arg(long)]
        name: Option<String>,
        /// Role matched against the permissions table, e.g. `agent`
        ///
        /// Omit it to be prompted.
        #[arg(long)]
        role: Option<String>,
    },
    /// List every service account
    #[command(name = "ls", alias = "list")]
    List,
    /// Stop a service account's keys from authenticating, reversibly
    Disable {
        #[arg(long)]
        email: String,
    },
    /// Re-enable a disabled service account
    Enable {
        #[arg(long)]
        email: String,
    },
    /// Delete a service account and, by cascade, every key it owns
    ///
    /// Refused without --yes. Irreversible: the account and every key it
    /// owns go together.
    Delete {
        #[arg(long)]
        email: String,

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
        /// Service account email; omit it to pick from a list
        #[arg(long)]
        email: Option<String>,
        /// Optional label for the key
        #[arg(long)]
        label: Option<String>,
        /// When the key stops working (RFC 3339). Omit for no expiry.
        #[arg(long, value_parser = crate::commands::keys::parse_rfc3339)]
        expires_at: Option<chrono::DateTime<chrono::Utc>>,
    },
    /// List a service account's keys (never shows key material)
    #[command(name = "ls", alias = "list")]
    List {
        #[arg(long)]
        email: String,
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
            let options = kernel::db::ConnectOptions::new(database_url);
            let pool = kernel::db::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
            let db = kernel::db::database_for_pool(&pool, otel::noop());
            let activity = crate::audit::for_pool(&pool, self.command.audit_id());
            let users = Users::new(Arc::clone(&db));
            let keys = ApiKeys::new(db);

            match &self.command {
                ServiceAccountCommand::Create { email, name, role } => {
                    handle_create(
                        &users,
                        &activity,
                        ctx.json,
                        email.clone(),
                        name.clone(),
                        role.clone(),
                    )
                    .await
                }

                ServiceAccountCommand::List => handle_list(&users, ctx.json).await,

                ServiceAccountCommand::Disable { email } => {
                    handle_set_banned(&users, &activity, ctx.json, email, true).await
                }

                ServiceAccountCommand::Enable { email } => {
                    handle_set_banned(&users, &activity, ctx.json, email, false).await
                }

                ServiceAccountCommand::Delete { email, .. } => {
                    handle_delete(&users, &activity, ctx.json, email).await
                }

                ServiceAccountCommand::Key { command } => {
                    handle_key(&users, &keys, &activity, ctx.json, command).await
                }
            }
        })
    }
}

impl ServiceAccountCommand {
    /// Ledger subject id for this invocation. Listing never appends.
    const fn audit_id(&self) -> &'static str {
        match self {
            Self::Create { .. } => "service-account create",
            Self::List => "service-account ls",
            Self::Disable { .. } => "service-account disable",
            Self::Enable { .. } => "service-account enable",
            Self::Delete { .. } => "service-account delete",
            Self::Key { command } => match command {
                KeyCommand::Create { .. } => "service-account key create",
                KeyCommand::List { .. } => "service-account key ls",
                KeyCommand::Revoke { .. } => "service-account key revoke",
            },
        }
    }

    /// The first `create` argument that wasn't given, for the pre-flight guard.
    fn missing_arg(&self) -> Option<&'static str> {
        match self {
            Self::Create { email, name, role } => Partial {
                email: email.clone(),
                name: name.clone(),
                role: role.clone(),
            }
            .complete()
            .err()
            .map(|given| given.missing_arg()),
            Self::Key {
                command: KeyCommand::Create { email: None, .. },
            } => Some("--email"),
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
    email: Option<String>,
    name: Option<String>,
    role: Option<String>,
}

impl Partial {
    /// `Ok` when the command line gave all three, so nothing needs asking;
    /// `Err(self)` hands the partial back to prompt on.
    fn complete(self) -> Result<CreateUser, Self> {
        let (Some(email), Some(name), Some(role)) = (
            self.email.as_deref(),
            self.name.as_deref(),
            self.role.as_deref(),
        ) else {
            return Err(self);
        };
        Ok(new_account(
            email.to_owned(),
            name.to_owned(),
            role.to_owned(),
        ))
    }

    const fn missing_arg(&self) -> &'static str {
        if self.email.is_none() {
            "--email"
        } else if self.name.is_none() {
            "--name"
        } else {
            "--role"
        }
    }

    fn prompt(self, reader: &mut dyn BufRead, writer: &mut dyn Write) -> crate::Result<CreateUser> {
        let email = match self.email {
            Some(given) => given,
            None => interactive::ask(
                Ask::text("Email").validate(|value: &String| {
                    kernel::validation::rules::email(value).map_err(|(_, why)| why)
                }),
                reader,
                writer,
            )?,
        };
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
        Ok(new_account(email, name, role))
    }
}

/// `email_verified` is true because nothing ever mails a service account: the
/// address is a name, and leaving it unverified would only block sign-in paths
/// this identity is already barred from.
const fn new_account(email: String, name: String, role: String) -> CreateUser {
    CreateUser {
        name,
        email,
        email_verified: Some(true),
        image: None,
        role: Some(role),
    }
}

#[cfg(test)]
mod parse;
