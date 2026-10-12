//! `charter users` — manage accounts directly against the database.
//!
//! An ordinary user is not an operator and is not a service account. Grant
//! control-plane access with `charter admin`, and create a passwordless
//! machine identity with `charter service-account`. This command does neither,
//! and it does not mint an API key.

mod errors;
mod handlers;
mod json;
#[cfg(test)]
mod parse;

pub(crate) use handlers::list_every;

use std::io::{BufRead, Write};
use std::sync::Arc;

use crate::prompt::Ask;
use kernel::db::auth::{Accounts, Users};
use kernel::types::Patch;

use crate::interactive;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter users create
  charter users create --email jane@example.com --name 'Jane Doe' --role editor
  charter users create --email jane@example.com --name 'Jane Doe' --password 'hunter2'
  charter users ls
  charter users ls --json
  charter users view jane@example.com
  charter users update jane@example.com --role editor
  charter users disable jane@example.com
  charter users delete jane@example.com --yes";

/// Manage accounts
///
/// A user can sign in when they have a password, and can call the API when
/// they hold a key from `charter api-keys`. The `role` column is matched
/// against permissions. Operator access is separate: use `charter admin`.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct UsersArgs {
    #[command(subcommand)]
    command: UsersCommand,
}

#[derive(clap::Subcommand, Debug)]
enum UsersCommand {
    /// List users
    #[command(name = "ls", alias = "list")]
    List {
        /// How many users to return
        #[arg(long, default_value_t = 100, value_parser = positive_limit)]
        limit: i64,

        /// How many users to skip
        #[arg(long, default_value_t = 0, value_parser = non_negative)]
        offset: i64,
    },

    /// Show one user
    #[command(alias = "show")]
    View {
        /// User id or email
        email: String,
    },

    /// Create a user
    ///
    /// Omit `--email` or `--name` on a terminal and this asks for them. Under
    /// `--json`, or when stdin isn't a terminal, a missing one is an error
    /// instead. This does not grant operator access and does not mint an API
    /// key.
    Create {
        /// Omit it to be prompted
        #[arg(long)]
        email: Option<String>,

        /// Omit it to be prompted
        #[arg(long)]
        name: Option<String>,

        /// Role matched against the permissions table
        #[arg(long)]
        role: Option<String>,

        /// Set a password so they can sign in
        ///
        /// Never prompted for: these prompts echo what you type, so a password
        /// would land in the terminal and in shell history-adjacent scrollback.
        #[arg(long)]
        password: Option<String>,
    },

    /// Change a user's name or role
    Update {
        /// User id or email
        email: String,

        /// Replacement display name
        #[arg(long)]
        name: Option<String>,

        /// Replacement role
        #[arg(long, conflicts_with = "clear_role")]
        role: Option<String>,

        /// Remove the role
        #[arg(long)]
        clear_role: bool,
    },

    /// Let a user's keys and sessions authenticate again
    Enable {
        /// User id or email
        email: String,
    },

    /// Stop a user's keys and sessions from authenticating
    Disable {
        /// User id or email
        email: String,
    },

    /// Delete a user and, by cascade, every key and session they own
    ///
    /// Refused without --yes. Irreversible.
    Delete {
        /// User id or email
        email: String,

        /// Confirm the deletion without prompting
        #[arg(long)]
        yes: bool,
    },
}

impl UsersArgs {
    /// Everything checked before a database connection is opened.
    fn preflight(&self, json: bool) -> crate::Result<()> {
        match &self.command {
            UsersCommand::Delete { yes: false, .. } => {
                return Err(crate::CliError::new(
                    crate::Code::ArgsConfirmationRequired,
                    "`users delete` permanently removes the user; every key and session they \
                     own cascades with them",
                )
                .with_step("Re-run with `--yes` to confirm."));
            }
            UsersCommand::Update {
                name: None,
                role: None,
                clear_role: false,
                ..
            } => {
                return Err(crate::CliError::new(
                    crate::Code::ArgsMissingRequired,
                    "nothing to update",
                )
                .with_step("Pass --name, --role, or --clear-role."));
            }
            UsersCommand::List { .. }
            | UsersCommand::View { .. }
            | UsersCommand::Create { .. }
            | UsersCommand::Update { .. }
            | UsersCommand::Enable { .. }
            | UsersCommand::Disable { .. }
            | UsersCommand::Delete { .. } => {}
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
        rt.block_on(self.dispatch(ctx, database_url))
    }

    async fn dispatch(&self, ctx: &crate::Ctx, database_url: String) -> crate::Result<()> {
        let options = kernel::db::ConnectOptions::new(database_url);
        let pool = kernel::db::connect(&options)
            .await
            .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
        let db = kernel::db::database_for_pool(&pool, otel::noop());
        let activity = crate::audit::for_pool(&pool, self.command.audit_id());
        let users = Users::new(Arc::clone(&db));
        let accounts = Accounts::new(db);

        match &self.command {
            UsersCommand::List { limit, offset } => {
                handlers::list(&users, ctx.json, *limit, *offset).await
            }
            UsersCommand::View { email } => handlers::view(&users, ctx.json, email).await,
            UsersCommand::Create {
                email,
                name,
                role,
                password,
            } => {
                let given = Partial {
                    email: email.clone(),
                    name: name.clone(),
                };
                let (email, name) = match given.complete() {
                    Ok(both) => both,
                    Err(given) if interactive::available(ctx.json) => {
                        let (mut reader, mut writer) = interactive::streams();
                        given.prompt(&mut reader, &mut writer)?
                    }
                    Err(given) => return Err(interactive::missing(given.missing_arg(), ctx.json)),
                };
                handlers::create(
                    &users,
                    &accounts,
                    &activity,
                    ctx.json,
                    handlers::NewUser {
                        email,
                        name,
                        role: role.clone(),
                        password: password.clone(),
                    },
                )
                .await
            }
            UsersCommand::Update {
                email,
                name,
                role,
                clear_role,
            } => {
                let role = if *clear_role {
                    Patch::Clear
                } else if let Some(role) = role {
                    Patch::Set(role.clone())
                } else {
                    Patch::Unchanged
                };
                handlers::update(&users, &activity, ctx.json, email, name.clone(), role).await
            }
            UsersCommand::Enable { email } => {
                handlers::set_banned(&users, &activity, ctx.json, email, false).await
            }
            UsersCommand::Disable { email } => {
                handlers::set_banned(&users, &activity, ctx.json, email, true).await
            }
            UsersCommand::Delete { email, .. } => {
                handlers::delete(&users, &activity, ctx.json, email).await
            }
        }
    }
}

impl UsersCommand {
    /// Ledger subject id for this invocation. Reads never append.
    const fn audit_id(&self) -> &'static str {
        match self {
            Self::List { .. } => "users ls",
            Self::View { .. } => "users view",
            Self::Create { .. } => "users create",
            Self::Update { .. } => "users update",
            Self::Enable { .. } => "users enable",
            Self::Disable { .. } => "users disable",
            Self::Delete { .. } => "users delete",
        }
    }

    /// The first `create` argument that wasn't given.
    fn missing_arg(&self) -> Option<&'static str> {
        match self {
            Self::Create { email, name, .. } => Partial {
                email: email.clone(),
                name: name.clone(),
            }
            .complete()
            .err()
            .map(|given| given.missing_arg()),
            Self::List { .. }
            | Self::View { .. }
            | Self::Update { .. }
            | Self::Enable { .. }
            | Self::Disable { .. }
            | Self::Delete { .. } => None,
        }
    }
}

/// The `users create` values the wizard can supply.
///
/// `--password` and `--role` are absent: a password must never be asked for,
/// and a role is optional.
#[derive(Debug, Default)]
struct Partial {
    email: Option<String>,
    name: Option<String>,
}

impl Partial {
    fn complete(self) -> Result<(String, String), Self> {
        let Self { email, name } = self;
        match (email, name) {
            (Some(email), Some(name)) => Ok((email, name)),
            (email, name) => Err(Self { email, name }),
        }
    }

    const fn missing_arg(&self) -> &'static str {
        if self.email.is_none() {
            "--email"
        } else {
            "--name"
        }
    }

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

fn positive_limit(raw: &str) -> Result<i64, String> {
    let value = raw
        .parse::<i64>()
        .map_err(|_| format!("expected an integer, got `{raw}`"))?;
    if value < 1 {
        return Err(format!("must be at least 1, got `{raw}`"));
    }
    Ok(value)
}

fn non_negative(raw: &str) -> Result<i64, String> {
    let value = raw
        .parse::<i64>()
        .map_err(|_| format!("expected an integer, got `{raw}`"))?;
    if value < 0 {
        return Err(format!("must be zero or more, got `{raw}`"));
    }
    Ok(value)
}
