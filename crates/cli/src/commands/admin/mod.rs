//! `charter admin` — grant and revoke control-plane access.
//!
//! An admin is an ordinary user row carrying an `admin_since` mark. This
//! command writes it. `POST /setup` also writes it, once, when
//! `CHARTER_SETUP_TOKEN` is set and no operator exists yet.

mod handlers;
mod json;

use std::io::{BufRead, Write};
use std::sync::Arc;

use crate::prompt::Ask;
use kernel::db::auth::{Accounts, ApiKeys, Users};

use crate::interactive;
use handlers::{handle_create, handle_grant, handle_key, handle_list, handle_revoke};

/// What `require_user` offers when an email doesn't resolve.
const LS_COMMAND: &str = "charter admin ls";

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter admin create
  charter admin create --email jane@example.com --name 'Jane Doe'
  charter admin create --email jane@example.com --name 'Jane Doe' --password 'hunter2'
  charter admin ls
  charter admin ls --json
  charter admin grant --email jane@example.com
  charter admin revoke --email jane@example.com
  charter admin key create --email jane@example.com --label laptop
  charter admin key revoke --id 00000000-0000-0000-0000-000000000000 --yes";

/// Manage control-plane operators
///
/// An admin is a user carrying a control-plane mark, so the session cookie or
/// API key they already use on the data plane also reaches the registry, the
/// metadata surface, and the ledger. The mark is independent of the `role`
/// column. This command sets it. The one-time /setup page can set it once,
/// when CHARTER_SETUP_TOKEN is configured and no operator exists yet.
// clap renders these doc comments verbatim as help text.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct AdminArgs {
    #[command(subcommand)]
    command: AdminCommand,
}

#[derive(clap::Subcommand, Debug)]
enum AdminCommand {
    /// Create an admin user and mint their first API key
    ///
    /// The key is printed once and never stored. Omit `--email` or `--name` on
    /// a terminal and this asks for them; when stdin isn't a terminal, or under
    /// `--json`, a missing one is an error instead — a script must never be
    /// answered by a prompt.
    Create {
        /// Omit it to be prompted
        #[arg(long)]
        email: Option<String>,
        /// Omit it to be prompted
        #[arg(long)]
        name: Option<String>,
        /// Set a password so they can also sign in
        ///
        /// Never prompted for: these prompts echo what you type, so a password
        /// would land in the terminal and in shell history-adjacent scrollback.
        #[arg(long)]
        password: Option<String>,
    },
    /// List admins and when each was granted access
    #[command(name = "ls", alias = "list")]
    List,
    /// Grant an existing user control-plane access
    ///
    /// Idempotent: an admin already marked keeps their original grant time.
    #[command(alias = "enable")]
    Grant {
        #[arg(long)]
        email: String,
    },
    /// Take control-plane access away from a user
    ///
    /// Effective on their next request. This does not ban the user: their
    /// account, sessions, and API keys keep working on the data plane.
    #[command(alias = "disable")]
    Revoke {
        #[arg(long)]
        email: String,
    },
    /// Manage an admin's API keys
    Key {
        #[command(subcommand)]
        command: KeyCommand,
    },
}

#[derive(clap::Subcommand, Debug)]
enum KeyCommand {
    /// Mint a key; the plaintext is printed once and never stored
    Create {
        /// Admin email; omit it to pick from a list
        #[arg(long)]
        email: Option<String>,
        /// Optional label for the key
        #[arg(long)]
        label: Option<String>,
        /// When the key stops working (RFC 3339). Omit for no expiry.
        #[arg(long, value_parser = crate::commands::keys::parse_rfc3339)]
        expires_at: Option<chrono::DateTime<chrono::Utc>>,
    },
    /// List an admin's keys (never shows key material)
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

impl AdminArgs {
    /// Everything checked before a database connection is opened, so a usage
    /// error or a refusal costs nothing.
    fn preflight(&self, json: bool) -> crate::Result<()> {
        // Checked before any DB work, mirroring `resources delete`: never
        // prompts, so this is safe for scripts and agents.
        match &self.command {
            AdminCommand::Key {
                command: KeyCommand::Revoke { yes, .. },
            } if !*yes => {
                return Err(crate::CliError::new(
                    crate::Code::ArgsConfirmationRequired,
                    "`admin key revoke` permanently deletes the key",
                )
                .with_step("Re-run with `--yes` to confirm."));
            }
            AdminCommand::Create { .. }
            | AdminCommand::List
            | AdminCommand::Grant { .. }
            | AdminCommand::Revoke { .. }
            | AdminCommand::Key { .. } => {}
        }

        // Only reachable when nothing can be asked — under `--json`, or off a
        // terminal.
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
            let accounts = Accounts::new(Arc::clone(&db));
            let keys = ApiKeys::new(db);

            match &self.command {
                AdminCommand::Create {
                    email,
                    name,
                    password,
                } => {
                    let given = Partial {
                        email: email.clone(),
                        name: name.clone(),
                    };
                    handle_create(
                        &users,
                        &accounts,
                        &keys,
                        &activity,
                        ctx.json,
                        given,
                        password.as_deref(),
                    )
                    .await
                }

                AdminCommand::List => handle_list(&users, ctx.json).await,

                AdminCommand::Grant { email } => {
                    handle_grant(&users, &activity, ctx.json, email).await
                }

                AdminCommand::Revoke { email } => {
                    handle_revoke(&users, &activity, ctx.json, email).await
                }

                AdminCommand::Key { command } => {
                    handle_key(&users, &keys, &activity, ctx.json, command).await
                }
            }
        })
    }
}

impl AdminCommand {
    /// Ledger subject id for this invocation. Listing never appends.
    const fn audit_id(&self) -> &'static str {
        match self {
            Self::Create { .. } => "admin create",
            Self::List => "admin ls",
            Self::Grant { .. } => "admin grant",
            Self::Revoke { .. } => "admin revoke",
            Self::Key { command } => match command {
                KeyCommand::Create { .. } => "admin key create",
                KeyCommand::List { .. } => "admin key ls",
                KeyCommand::Revoke { .. } => "admin key revoke",
            },
        }
    }

    /// The first argument that wasn't given, for the pre-flight guard.
    fn missing_arg(&self) -> Option<&'static str> {
        match self {
            Self::Create { email, name, .. } => Partial {
                email: email.clone(),
                name: name.clone(),
            }
            .complete()
            .err()
            .map(|given| given.missing_arg()),
            Self::Key {
                command: KeyCommand::Create { email: None, .. },
            } => Some("--email"),
            Self::List | Self::Grant { .. } | Self::Revoke { .. } | Self::Key { .. } => None,
        }
    }
}

/// The `admin create` values the wizard can supply, as parsed.
#[derive(Debug, Default)]
struct Partial {
    email: Option<String>,
    name: Option<String>,
}

impl Partial {
    /// `Ok((email, name))` when the command line gave both; `Err(self)` hands
    /// the partial back to prompt on.
    fn complete(self) -> Result<(String, String), Self> {
        let (Some(email), Some(name)) = (self.email.as_deref(), self.name.as_deref()) else {
            return Err(self);
        };
        Ok((email.to_owned(), name.to_owned()))
    }

    const fn missing_arg(&self) -> &'static str {
        if self.email.is_none() {
            "--email"
        } else {
            "--name"
        }
    }

    /// `--password` is deliberately absent here; see its help text.
    fn prompt(
        self,
        reader: &mut dyn BufRead,
        writer: &mut dyn Write,
    ) -> crate::Result<(String, String)> {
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
            None => interactive::ask(Ask::text("Full name"), reader, writer)?,
        };
        Ok((email, name))
    }
}

#[cfg(test)]
mod parse;
