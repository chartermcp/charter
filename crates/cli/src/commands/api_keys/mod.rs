//! `charter api-keys` — mint, list, and revoke API keys for any user.
//!
//! `charter admin key` and `charter service-account key` stay as the scoped
//! shortcuts. This command is the one that works for an ordinary user too.
//! The plaintext is printed once; only its hash is stored.

#[cfg(test)]
mod parse;

use std::sync::Arc;

use crate::prompt::{Ask, Select};
use kernel::db::auth::{ApiKeys, UserRow, Users};

use super::users;
use crate::commands::keys;
use crate::interactive;

/// What `require_user` offers when an email doesn't resolve.
const LS_COMMAND: &str = "charter users ls";

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter api-keys create --email jane@example.com --label laptop
  charter api-keys ls --email jane@example.com
  charter api-keys ls --email jane@example.com --json
  charter api-keys revoke --id 00000000-0000-0000-0000-000000000000 --yes";

/// Manage API keys
///
/// A key authenticates as the user who owns it. The plaintext is printed once
/// at creation and never stored. Listing shows the prefix, never the secret.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ApiKeysArgs {
    #[command(subcommand)]
    command: ApiKeysCommand,
}

#[derive(clap::Subcommand, Debug)]
enum ApiKeysCommand {
    /// Mint a key. The plaintext is printed once and never stored.
    Create {
        /// User email; omit it to pick from a list
        #[arg(long)]
        email: Option<String>,

        /// Optional label for the key
        #[arg(long)]
        label: Option<String>,

        /// When the key stops working (RFC 3339). Omit for no expiry.
        #[arg(long, value_parser = crate::commands::keys::parse_rfc3339)]
        expires_at: Option<chrono::DateTime<chrono::Utc>>,
    },

    /// List a user's keys (never shows key material)
    #[command(name = "ls", alias = "list")]
    List {
        /// User email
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

impl ApiKeysArgs {
    /// Everything checked before a database connection is opened.
    fn preflight(&self, json: bool) -> crate::Result<()> {
        match &self.command {
            ApiKeysCommand::Revoke { yes: false, .. } => {
                return Err(crate::CliError::new(
                    crate::Code::ArgsConfirmationRequired,
                    "`api-keys revoke` permanently deletes the key",
                )
                .with_step("Re-run with `--yes` to confirm."));
            }
            ApiKeysCommand::Create { .. }
            | ApiKeysCommand::List { .. }
            | ApiKeysCommand::Revoke { .. } => {}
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
            let api_keys = ApiKeys::new(db);

            match &self.command {
                ApiKeysCommand::Create {
                    email,
                    label,
                    expires_at,
                } => {
                    let email = resolve_email(&users, email.as_deref(), ctx.json).await?;
                    keys::handle_key_create(
                        &users,
                        &api_keys,
                        &activity,
                        ctx.json,
                        &email,
                        LS_COMMAND,
                        label.as_deref(),
                        *expires_at,
                    )
                    .await
                }
                ApiKeysCommand::List { email } => {
                    keys::handle_key_list(&users, &api_keys, ctx.json, email, LS_COMMAND).await
                }
                ApiKeysCommand::Revoke { id, .. } => {
                    keys::handle_key_revoke(
                        &api_keys,
                        &activity,
                        ctx.json,
                        *id,
                        "charter api-keys ls",
                    )
                    .await
                }
            }
        })
    }
}

impl ApiKeysCommand {
    /// Ledger subject id for this invocation. Listing never appends.
    const fn audit_id(&self) -> &'static str {
        match self {
            Self::Create { .. } => "api-keys create",
            Self::List { .. } => "api-keys ls",
            Self::Revoke { .. } => "api-keys revoke",
        }
    }

    /// The first argument that wasn't given, for the pre-flight guard.
    const fn missing_arg(&self) -> Option<&'static str> {
        match self {
            Self::Create { email: None, .. } => Some("--email"),
            Self::Create { .. } | Self::List { .. } | Self::Revoke { .. } => None,
        }
    }
}

/// The user a key belongs to: given on the command line, or picked from the
/// users that exist. A lookup failure falls back to typing one.
async fn resolve_email(users: &Users, given: Option<&str>, json: bool) -> crate::Result<String> {
    if let Some(given) = given {
        return Ok(given.to_owned());
    }
    if !interactive::available(json) {
        return Err(interactive::missing("--email", json));
    }

    let emails: Vec<String> = users::list_every(users)
        .await
        .map(|rows| rows.into_iter().map(|row: UserRow| row.email).collect())
        .unwrap_or_default();

    let (mut reader, mut writer) = interactive::streams();
    if emails.is_empty() {
        return interactive::ask(
            Ask::text("Email").validate(|value: &String| {
                kernel::validation::rules::email(value).map_err(|(_, why)| why)
            }),
            &mut reader,
            &mut writer,
        );
    }
    interactive::select(
        Select::new("User", emails).default(0),
        interactive::Menus::detect(),
        &mut reader,
        &mut writer,
    )
}
