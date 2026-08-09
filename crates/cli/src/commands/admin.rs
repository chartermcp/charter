//! `charter admin` — create control-plane operators.
//!
//! Creating the row is the invitation: signing in never creates an admin, so
//! the named person's first sign-in claims a row someone already made for them.
//!
//! CLI-only. No HTTP route grants operator access.

use std::sync::Arc;

use db::Database;
use db::auth::{AdminIdentities, Admins, CreateAdmin};
use server::password;

use crate::output;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter admin create --email jane@example.com --name 'Jane Doe'
  charter admin list
  charter admin disable --email jane@example.com
  charter admin link-identity --email jane@example.com \\
      --issuer https://keycloak.example.com/realms/charter --subject 7f3c...";

/// Manage control-plane operators
///
/// Admins administer Charter itself: the registry, the metadata surface, and
/// the ledger. They are a separate identity from the users of your API, so no
/// change to a user's record can grant control-plane access.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct AdminArgs {
    #[command(subcommand)]
    command: AdminCommand,
}

#[derive(clap::Subcommand, Debug)]
enum AdminCommand {
    /// Create an admin, to be claimed by its first verified sign-in
    Create {
        #[arg(long)]
        email: String,
        #[arg(long)]
        name: String,
        /// Set a password for `charter dev` login (dev only; refused in production)
        #[arg(long)]
        password: Option<String>,
    },
    /// List admins and their linked identities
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
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        // Checked before touching the database so the refusal is immediate and
        // unambiguous. Defense in depth only: the dev issuer that consumes this
        // hash cannot be constructed under `charter serve` at all.
        if let AdminCommand::Create {
            password: Some(_), ..
        } = &self.command
            && is_production()
        {
            return Err(std::io::Error::other(
                "`--password` sets a credential for the `charter dev` login, which is \
                 never enabled in production. Refusing because APP_ENV is production.",
            ));
        }

        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;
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
                            password::hash(p).map_err(|err| std::io::Error::other(err.to_string()))
                        })
                        .transpose()?;

                    let row = admins
                        .create(CreateAdmin {
                            name: name.clone(),
                            email: email.clone(),
                            password_hash,
                        })
                        .await
                        .map_err(std::io::Error::other)?;

                    output::status(format_args!(
                        "Created admin `{}`. Their first sign-in with a verified \
                         `{}` claims this row.",
                        row.name, row.email
                    ))?;
                    output::result(format_args!("{}", row.id))?;
                }

                AdminCommand::List => {
                    let rows = admins.list().await.map_err(std::io::Error::other)?;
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
                            .map_err(std::io::Error::other)?;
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
                        .map_err(std::io::Error::other)?;
                    output::status(format_args!("Disabled `{email}`."))?;
                }

                AdminCommand::Enable { email } => {
                    let row = require_admin(&admins, email).await?;
                    admins
                        .set_disabled(row.id, false)
                        .await
                        .map_err(std::io::Error::other)?;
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
                        .map_err(std::io::Error::other)?;
                    output::status(format_args!("Linked {issuer}#{subject} to `{email}`."))?;
                }

                AdminCommand::Unlink { issuer, subject } => {
                    let removed = identities
                        .unlink(issuer, subject)
                        .await
                        .map_err(std::io::Error::other)?;
                    if !removed {
                        return Err(std::io::Error::other(format!(
                            "no identity bound for {issuer}#{subject}"
                        )));
                    }
                    output::status(format_args!("Unlinked {issuer}#{subject}."))?;
                }

                AdminCommand::Delete { email } => {
                    let row = require_admin(&admins, email).await?;
                    admins.delete(row.id).await.map_err(std::io::Error::other)?;
                    output::status(format_args!(
                        "Deleted `{email}` and all of its identity bindings."
                    ))?;
                }
            }

            Ok(())
        })
    }
}

/// Whether `APP_ENV` names a production environment, matching how
/// `AuthConfig::from_env` reads the same variable.
fn is_production() -> bool {
    matches!(
        std::env::var("APP_ENV").as_deref(),
        Ok("production" | "prod")
    )
}

/// Look up by email, turning "no such admin" into a clear error rather than a
/// silent no-op.
async fn require_admin(admins: &Admins, email: &str) -> std::io::Result<db::auth::AdminRow> {
    admins
        .find_by_email(email)
        .await
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::Error::other(format!("no admin with email `{email}`")))
}
