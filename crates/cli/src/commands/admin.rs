//! `charter admin` — create control-plane operators.
//!
//! Creating the row is the invitation: signing in never creates an admin, so
//! the named person's first sign-in claims a row someone already made for them.
//!
//! CLI-only. No HTTP route grants operator access.

use std::io::{BufRead, Write};
use std::sync::Arc;

use db::Database;
use db::auth::{AdminIdentities, Admins, CreateAdmin};
use prompt::Ask;
use server::password;

use crate::{interactive, output};

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter admin create
  charter admin create --email jane@example.com --name 'Jane Doe'
  charter admin ls
  charter admin disable --email jane@example.com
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
    /// stdin isn't a terminal, a missing one is an error instead.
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
    Delete {
        #[arg(long)]
        email: String,
    },
}

impl AdminArgs {
    /// Everything checked before a database connection is opened, so a usage
    /// error or a refusal costs nothing.
    fn preflight(&self) -> crate::Result<()> {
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
        if !interactive::available(false)
            && let Some(arg) = self.command.missing_arg()
        {
            return Err(interactive::missing(arg, false));
        }

        Ok(())
    }

    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> crate::Result<()> {
        self.preflight()?;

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
                    // `argon2::password_hash::Error` is `no_std` and so doesn't
                    // implement `std::error::Error`; carry its message across.
                    let password_hash = password
                        .as_deref()
                        .map(|p| {
                            password::hash(p).map_err(|err| {
                                crate::CliError::new(crate::Code::AuthHashFailed, err.to_string())
                            })
                        })
                        .transpose()?;

                    let given = Partial {
                        email: email.clone(),
                        name: name.clone(),
                    };
                    let (email, name) = match given.complete() {
                        Ok(both) => both,
                        Err(given) if interactive::available(false) => {
                            let (mut reader, mut writer) = interactive::streams();
                            given.prompt(&mut reader, &mut writer)?
                        }
                        Err(given) => return Err(interactive::missing(given.missing_arg(), false)),
                    };

                    let row = admins
                        .create(CreateAdmin {
                            name,
                            email,
                            password_hash,
                        })
                        .await
                        .map_err(crate::CliError::from)?;

                    output::status(format_args!(
                        "Created admin `{}`. Their first sign-in with a verified \
                         `{}` claims this row.",
                        row.name, row.email
                    ))?;
                    output::result(format_args!("{}", row.id))?;
                }

                AdminCommand::List => {
                    let rows = admins.list().await.map_err(crate::CliError::from)?;
                    if rows.is_empty() {
                        output::status(format_args!(
                            "No admins. Create one with `charter admin create`."
                        ))?;
                        return Ok(());
                    }
                    for row in rows {
                        let linked = identities
                            .list_for_admin(row.id)
                            .await
                            .map_err(crate::CliError::from)?;
                        let state = if row.disabled { "disabled" } else { "enabled" };
                        let bindings = if linked.is_empty() {
                            "unclaimed".to_owned()
                        } else {
                            linked
                                .iter()
                                .map(|i| format!("{}#{}", i.issuer, i.subject))
                                .collect::<Vec<_>>()
                                .join(",")
                        };
                        output::result(format_args!(
                            "{}\t{}\t{}\t{}\t{}",
                            row.id, row.email, row.name, state, bindings
                        ))?;
                    }
                }

                AdminCommand::Disable { email } => {
                    let row = require_admin(&admins, email).await?;
                    admins
                        .set_disabled(row.id, true)
                        .await
                        .map_err(crate::CliError::from)?;
                    output::status(format_args!("Disabled `{email}`."))?;
                }

                AdminCommand::Enable { email } => {
                    let row = require_admin(&admins, email).await?;
                    admins
                        .set_disabled(row.id, false)
                        .await
                        .map_err(crate::CliError::from)?;
                    output::status(format_args!("Enabled `{email}`."))?;
                }

                AdminCommand::LinkIdentity {
                    email,
                    issuer,
                    subject,
                } => {
                    let row = require_admin(&admins, email).await?;
                    identities
                        .link(db::auth::LinkAdminIdentity {
                            admin_id: row.id,
                            issuer: issuer.clone(),
                            subject: subject.clone(),
                            email: row.email.clone(),
                        })
                        .await
                        .map_err(crate::CliError::from)?;
                    output::status(format_args!("Linked {issuer}#{subject} to `{email}`."))?;
                }

                AdminCommand::Unlink { issuer, subject } => {
                    let removed = identities
                        .unlink(issuer, subject)
                        .await
                        .map_err(crate::CliError::from)?;
                    if !removed {
                        return Err(crate::CliError::not_found(
                            format!("no identity bound for {issuer}#{subject}"),
                            "charter admin ls",
                        ));
                    }
                    output::status(format_args!("Unlinked {issuer}#{subject}."))?;
                }

                AdminCommand::Delete { email } => {
                    let row = require_admin(&admins, email).await?;
                    admins.delete(row.id).await.map_err(crate::CliError::from)?;
                    output::status(format_args!(
                        "Deleted `{email}` and all of its identity bindings."
                    ))?;
                }
            }

            Ok(())
        })
    }
}

/// Look up by email, turning "no such admin" into a clear error rather than a
/// silent no-op.
async fn require_admin(admins: &Admins, email: &str) -> crate::Result<db::auth::AdminRow> {
    admins
        .find_by_email(email)
        .await
        .map_err(crate::CliError::from)?
        .ok_or_else(|| {
            crate::CliError::not_found(format!("no admin with email `{email}`"), "charter admin ls")
        })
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
mod tests {
    use std::io::Cursor;

    use super::*;

    fn input(text: &str) -> Cursor<Vec<u8>> {
        Cursor::new(text.as_bytes().to_vec())
    }

    /// Standalone parser to exercise the derive without the whole `charter`
    /// command tree in the way.
    #[derive(clap::Parser, Debug)]
    struct OnlyAdmin {
        #[command(flatten)]
        args: AdminArgs,
    }

    fn parse(argv: &[&str]) -> AdminArgs {
        <OnlyAdmin as clap::Parser>::try_parse_from(argv)
            .expect("parse")
            .args
    }

    #[test]
    fn the_derive_is_well_formed() {
        <AdminArgs as clap::Args>::augment_args(clap::Command::new("admin")).debug_assert();
    }

    #[test]
    fn ls_is_the_canonical_name_for_list() {
        assert!(matches!(
            parse(&["admin", "ls"]).command,
            AdminCommand::List
        ));
    }

    #[test]
    fn list_still_works_as_an_alias_for_ls() {
        assert!(matches!(
            parse(&["admin", "list"]).command,
            AdminCommand::List
        ));
    }

    #[test]
    fn missing_arg_names_the_first_absent_one() {
        assert_eq!(Partial::default().missing_arg(), "--email");
        assert_eq!(
            Partial {
                email: Some("jane@example.com".to_owned()),
                ..Partial::default()
            }
            .missing_arg(),
            "--name"
        );
    }

    #[test]
    fn a_complete_command_line_needs_no_prompting() {
        let given = Partial {
            email: Some("jane@example.com".to_owned()),
            name: Some("Jane Doe".to_owned()),
        };

        let (email, name) = given.complete().expect("nothing left to ask");

        assert_eq!(email, "jane@example.com");
        assert_eq!(name, "Jane Doe");
    }

    #[test]
    fn the_wizard_asks_for_the_email_and_name() {
        let mut out = Vec::new();

        let (email, name) = Partial::default()
            .prompt(&mut input("jane@example.com\nJane Doe\n"), &mut out)
            .unwrap();

        assert_eq!(email, "jane@example.com");
        assert_eq!(name, "Jane Doe");
    }

    #[test]
    fn the_wizard_reprompts_an_address_that_is_not_an_email() {
        let mut out = Vec::new();

        let (email, _) = Partial::default()
            .prompt(&mut input("jane\njane@example.com\nJane Doe\n"), &mut out)
            .unwrap();

        assert_eq!(email, "jane@example.com");
        assert!(!String::from_utf8(out).unwrap().is_empty());
    }

    /// A password must never be asked for: these prompts echo.
    #[test]
    fn the_wizard_never_asks_for_a_password() {
        let mut out = Vec::new();

        Partial::default()
            .prompt(&mut input("jane@example.com\nJane Doe\n"), &mut out)
            .unwrap();

        let printed = String::from_utf8(out).unwrap().to_lowercase();
        assert!(!printed.contains("password"), "{printed}");
    }
}
