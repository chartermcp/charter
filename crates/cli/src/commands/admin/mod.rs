//! `charter admin` — create control-plane operators.
//!
//! Creating the row is the invitation: signing in never creates an admin, so
//! the named person's first sign-in claims a row someone already made for them.
//!
//! CLI-only. No HTTP route grants operator access.

mod handlers;
mod json;

use std::io::{BufRead, Write};
use std::sync::Arc;

use db::Database;
use db::auth::{AdminIdentities, Admins};
use prompt::Ask;

use crate::interactive;
use handlers::{
    handle_create, handle_delete, handle_link, handle_list, handle_set_disabled, handle_unlink,
};

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter admin create
  charter admin create --email jane@example.com --name 'Jane Doe'
  charter admin ls
  charter admin ls --json
  charter admin disable --email jane@example.com
  charter admin delete --email jane@example.com --yes
  charter admin link-identity --email jane@example.com \\
      --issuer https://keycloak.example.com/realms/charter --subject 7f3c...";

/// Manage control-plane operators
///
/// Admins administer Charter itself: the registry, the metadata surface, and
/// the ledger. They are a separate identity from the users of your API, so no
/// change to a user's record can grant control-plane access.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct AdminArgs {
    #[command(subcommand)]
    command: AdminCommand,
}

#[derive(clap::Subcommand, Debug)]
enum AdminCommand {
    /// Create an admin, to be claimed by its first verified sign-in
    ///
    /// Omit `--email` or `--name` on a terminal and this asks for them; when
    /// stdin isn't a terminal, or under `--json`, a missing one is an error
    /// instead — a script must never be answered by a prompt.
    Create {
        /// Omit it to be prompted
        #[arg(long)]
        email: Option<String>,
        /// Omit it to be prompted
        #[arg(long)]
        name: Option<String>,
        /// Set a password for `charter dev` login (dev only; refused in production)
        ///
        /// Never prompted for: these prompts echo what you type, so a password
        /// would land in the terminal and in shell history-adjacent scrollback.
        #[arg(long)]
        password: Option<String>,
    },
    /// List admins and their linked identities
    #[command(name = "ls", alias = "list")]
    List,
    /// Revoke an admin's access, reversibly
    Disable {
        #[arg(long)]
        email: String,
    },
    /// Restore a disabled admin
    Enable {
        #[arg(long)]
        email: String,
    },
    /// Bind an IdP identity to an admin by hand
    ///
    /// Needed when an admin already holds one identity, since automatic
    /// linking only ever claims an unclaimed row.
    LinkIdentity {
        #[arg(long)]
        email: String,
        /// The token's `iss` claim, exactly as the IdP emits it
        #[arg(long)]
        issuer: String,
        /// The token's `sub` claim
        #[arg(long)]
        subject: String,
    },
    /// Remove a binding, so the identity can be claimed again
    Unlink {
        #[arg(long)]
        issuer: String,
        #[arg(long)]
        subject: String,
    },
    /// Delete an admin and all of its identity bindings
    ///
    /// Refused without --yes. Irreversible: the admin and every identity
    /// binding go together.
    Delete {
        #[arg(long)]
        email: String,

        /// Confirm the deletion without prompting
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
        if let AdminCommand::Delete { yes, .. } = &self.command
            && !*yes
        {
            return Err(crate::CliError::new(
                crate::Code::ArgsConfirmationRequired,
                "`admin delete` permanently removes the admin and all of its identity bindings",
            )
            .with_step("Re-run with `--yes` to confirm."));
        }

        // Defense in depth only: the dev issuer that consumes this hash cannot
        // be constructed under `charter serve` at all.
        if let AdminCommand::Create {
            password: Some(_), ..
        } = &self.command
            && server::is_production()
        {
            return Err(crate::CliError::new(
                crate::Code::RuntimeProductionRefused,
                "`--password` sets a credential for the `charter dev` login, which is never \
                 enabled in production",
            )
            .with_detail("Refusing because APP_ENV says this is production.")
            .with_step("Drop `--password` and bind an OIDC identity instead."));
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
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
            let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool));
            let admins = Admins::new(Arc::clone(&db));
            let identities = AdminIdentities::new(db);

            match &self.command {
                AdminCommand::Create {
                    email,
                    name,
                    password,
                } => {
                    handle_create(
                        &admins,
                        ctx.json,
                        email.clone(),
                        name.clone(),
                        password.as_deref(),
                    )
                    .await
                }

                AdminCommand::List => handle_list(&admins, &identities, ctx.json).await,

                AdminCommand::Disable { email } => {
                    handle_set_disabled(&admins, ctx.json, email, true).await
                }

                AdminCommand::Enable { email } => {
                    handle_set_disabled(&admins, ctx.json, email, false).await
                }

                AdminCommand::LinkIdentity {
                    email,
                    issuer,
                    subject,
                } => handle_link(&admins, &identities, ctx.json, email, issuer, subject).await,

                AdminCommand::Unlink { issuer, subject } => {
                    handle_unlink(&identities, ctx.json, issuer, subject).await
                }

                AdminCommand::Delete { email, .. } => handle_delete(&admins, ctx.json, email).await,
            }
        })
    }
}

impl AdminCommand {
    /// The first `create` argument that wasn't given, for the pre-flight guard.
    fn missing_arg(&self) -> Option<&'static str> {
        let Self::Create { email, name, .. } = self else {
            return None;
        };
        Partial {
            email: email.clone(),
            name: name.clone(),
        }
        .complete()
        .err()
        .map(|given| given.missing_arg())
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
                    validation::rules::email(value).map_err(|(_, why)| why)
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
