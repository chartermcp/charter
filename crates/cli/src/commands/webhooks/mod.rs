//! `charter webhooks` — manage outbound event hooks directly against the
//! database, without going through the HTTP API.
//!
//! CLI-only, like `charter resources`: no session is required. `--json` is
//! the global flag. The signing secret is never printed; nothing here writes
//! one, matching the HTTP API.

mod errors;
mod handlers;
mod json;
#[cfg(test)]
mod parse;
mod validate;

use std::io::{BufRead, Write};

use crate::prompt::Ask;
use serde_json::Value;

use crate::interactive;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter webhooks create
  charter webhooks create posts-hook --url https://hooks.example.com/posts --event-pattern 'posts.*'
  charter webhooks ls
  charter webhooks ls --json
  charter webhooks view posts-hook
  charter webhooks update posts-hook --url https://hooks.example.com/v2
  charter webhooks disable posts-hook
  charter webhooks delete posts-hook --yes";

/// Manage outbound webhooks
///
/// A webhook is a URL Charter POSTs to when a record event matches its
/// pattern. This talks to the database directly, the same way `charter
/// resources` does, rather than through the HTTP metadata API. Signing
/// secrets are not set or shown here.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct WebhooksArgs {
    #[command(subcommand)]
    command: WebhooksCommand,
}

#[derive(clap::Subcommand, Debug)]
enum WebhooksCommand {
    /// List every webhook
    #[command(name = "ls", alias = "list")]
    List,

    /// Show one webhook
    #[command(alias = "show")]
    View {
        /// Webhook id or name
        name: String,
    },

    /// Create a webhook
    ///
    /// Omit the name, URL, or event pattern on a terminal and this asks for
    /// whichever is missing. Under `--json`, or when stdin isn't a terminal,
    /// a missing one is an error instead.
    Create {
        /// Name. Omit it to be prompted
        name: Option<String>,

        /// URL to POST events to
        #[arg(long)]
        url: Option<String>,

        /// Events to deliver, such as `posts.*`
        #[arg(long)]
        event_pattern: Option<String>,

        /// Create it enabled (the default)
        #[arg(long, conflicts_with = "disabled")]
        enabled: bool,

        /// Create it without delivering events yet
        #[arg(long)]
        disabled: bool,

        /// Extra request headers, as a JSON object of strings
        #[arg(long, value_parser = crate::flags::json_value)]
        headers: Option<Value>,

        /// Retry policy, as a JSON object
        ///
        /// Keys: `maxAttempts`, `backoffMultiplier`, `initialDelayMs`,
        /// `maxDelayMs`. Snake-case names are accepted too.
        #[arg(long, value_parser = crate::flags::json_value)]
        retry: Option<Value>,

        /// Field names to keep on before/after in deliveries (not UUIDs)
        #[arg(long, value_delimiter = ',')]
        field_ids: Vec<String>,
    },

    /// Change a webhook's URL, pattern, headers, retry policy, or fields
    Update {
        /// Webhook id or name
        name: String,

        /// Replacement URL
        #[arg(long)]
        url: Option<String>,

        /// Replacement event pattern
        #[arg(long)]
        event_pattern: Option<String>,

        /// Replacement headers, as a JSON object of strings
        #[arg(long, value_parser = crate::flags::json_value, conflicts_with = "clear_headers")]
        headers: Option<Value>,

        /// Remove the headers
        #[arg(long)]
        clear_headers: bool,

        /// Replacement retry policy, as a JSON object
        #[arg(long, value_parser = crate::flags::json_value, conflicts_with = "clear_retry")]
        retry: Option<Value>,

        /// Remove the retry policy
        #[arg(long)]
        clear_retry: bool,

        /// Replacement field names to keep on before/after (not UUIDs)
        #[arg(long, value_delimiter = ',', conflicts_with = "clear_field_ids")]
        field_ids: Vec<String>,

        /// Stop trimming deliveries; send the full record again
        #[arg(long)]
        clear_field_ids: bool,
    },

    /// Deliver events for a webhook
    Enable {
        /// Webhook id or name
        name: String,
    },

    /// Stop delivering events for a webhook
    Disable {
        /// Webhook id or name
        name: String,
    },

    /// Delete a webhook
    ///
    /// Refused without --yes. Irreversible: deliveries already queued are
    /// dropped when they next run, because the row is gone.
    Delete {
        /// Webhook id or name
        name: String,

        /// Confirm the deletion without prompting
        #[arg(long)]
        yes: bool,
    },
}

/// Values `webhooks create` collects, once prompting is done.
struct Draft {
    name: String,
    url: String,
    event_pattern: String,
    enabled: Option<bool>,
    headers: Option<Value>,
    retry: Option<Value>,
    field_ids: Vec<String>,
}

impl WebhooksArgs {
    /// Everything checked before a database connection is opened.
    fn preflight(&self, json: bool) -> crate::Result<()> {
        match &self.command {
            WebhooksCommand::Delete { yes: false, .. } => {
                return Err(crate::CliError::new(
                    crate::Code::ArgsConfirmationRequired,
                    "`webhooks delete` permanently removes the webhook",
                )
                .with_step("Re-run with `--yes` to confirm."));
            }
            WebhooksCommand::Update {
                url: None,
                event_pattern: None,
                headers: None,
                clear_headers: false,
                retry: None,
                clear_retry: false,
                field_ids,
                clear_field_ids: false,
                ..
            } if field_ids.is_empty() => {
                return Err(crate::CliError::new(
                    crate::Code::ArgsMissingRequired,
                    "nothing to update",
                )
                .with_step(
                    "Pass at least one of --url, --event-pattern, --headers, --retry, \
                     --field-ids, or a --clear-* flag.",
                ));
            }
            WebhooksCommand::List
            | WebhooksCommand::View { .. }
            | WebhooksCommand::Create { .. }
            | WebhooksCommand::Update { .. }
            | WebhooksCommand::Enable { .. }
            | WebhooksCommand::Disable { .. }
            | WebhooksCommand::Delete { .. } => {}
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
        let webhooks = kernel::db::Webhooks::new(db);

        match &self.command {
            WebhooksCommand::List => handlers::list(&webhooks, ctx.json).await,
            WebhooksCommand::View { name } => handlers::view(&webhooks, ctx.json, name).await,
            WebhooksCommand::Create {
                name,
                url,
                event_pattern,
                enabled,
                disabled,
                headers,
                retry,
                field_ids,
            } => {
                let given = Partial {
                    name: name.clone(),
                    url: url.clone(),
                    event_pattern: event_pattern.clone(),
                };
                let (name, url, event_pattern) = match given.complete() {
                    Ok(ready) => ready,
                    Err(given) if interactive::available(ctx.json) => {
                        let (mut reader, mut writer) = interactive::streams();
                        given.prompt(&mut reader, &mut writer)?
                    }
                    Err(given) => return Err(interactive::missing(given.missing_arg(), ctx.json)),
                };
                handlers::create(
                    &webhooks,
                    &activity,
                    ctx.json,
                    Draft {
                        name,
                        url,
                        event_pattern,
                        enabled: enabled_flag(*enabled, *disabled),
                        headers: headers.clone(),
                        retry: retry.clone(),
                        field_ids: field_ids.clone(),
                    },
                )
                .await
            }
            WebhooksCommand::Update {
                name,
                url,
                event_pattern,
                headers,
                clear_headers,
                retry,
                clear_retry,
                field_ids,
                clear_field_ids,
            } => {
                handlers::update(
                    &webhooks,
                    &activity,
                    ctx.json,
                    name,
                    handlers::PatchDraft {
                        url: url.clone(),
                        event_pattern: event_pattern.clone(),
                        headers: headers.clone(),
                        clear_headers: *clear_headers,
                        retry: retry.clone(),
                        clear_retry: *clear_retry,
                        field_ids: field_ids.clone(),
                        clear_field_ids: *clear_field_ids,
                    },
                )
                .await
            }
            WebhooksCommand::Enable { name } => {
                handlers::set_enabled(&webhooks, &activity, ctx.json, name, true).await
            }
            WebhooksCommand::Disable { name } => {
                handlers::set_enabled(&webhooks, &activity, ctx.json, name, false).await
            }
            WebhooksCommand::Delete { name, .. } => {
                handlers::delete(&webhooks, &activity, ctx.json, name).await
            }
        }
    }
}

impl WebhooksCommand {
    /// Ledger subject id for this invocation. Reads never append.
    const fn audit_id(&self) -> &'static str {
        match self {
            Self::List => "webhooks ls",
            Self::View { .. } => "webhooks view",
            Self::Create { .. } => "webhooks create",
            Self::Update { .. } => "webhooks update",
            Self::Enable { .. } => "webhooks enable",
            Self::Disable { .. } => "webhooks disable",
            Self::Delete { .. } => "webhooks delete",
        }
    }

    /// The first `create` argument that wasn't given.
    fn missing_arg(&self) -> Option<&'static str> {
        match self {
            Self::Create {
                name,
                url,
                event_pattern,
                ..
            } => Partial {
                name: name.clone(),
                url: url.clone(),
                event_pattern: event_pattern.clone(),
            }
            .complete()
            .err()
            .map(|given| given.missing_arg()),
            Self::List
            | Self::View { .. }
            | Self::Update { .. }
            | Self::Enable { .. }
            | Self::Disable { .. }
            | Self::Delete { .. } => None,
        }
    }
}

const fn enabled_flag(enabled: bool, disabled: bool) -> Option<bool> {
    if disabled {
        Some(false)
    } else if enabled {
        Some(true)
    } else {
        None
    }
}

/// The `webhooks create` values the wizard can supply.
#[derive(Debug, Default)]
struct Partial {
    name: Option<String>,
    url: Option<String>,
    event_pattern: Option<String>,
}

impl Partial {
    fn complete(self) -> Result<(String, String, String), Self> {
        let Self {
            name,
            url,
            event_pattern,
        } = self;
        match (name, url, event_pattern) {
            (Some(name), Some(url), Some(event_pattern)) => Ok((name, url, event_pattern)),
            (name, url, event_pattern) => Err(Self {
                name,
                url,
                event_pattern,
            }),
        }
    }

    const fn missing_arg(&self) -> &'static str {
        if self.name.is_none() {
            "NAME"
        } else if self.url.is_none() {
            "--url"
        } else {
            "--event-pattern"
        }
    }

    fn prompt(
        self,
        reader: &mut dyn BufRead,
        writer: &mut dyn Write,
    ) -> crate::Result<(String, String, String)> {
        let name = match self.name {
            Some(given) => given,
            None => interactive::ask(
                Ask::text("Name").validate(|value: &String| validate::name_message(value)),
                reader,
                writer,
            )?,
        };
        let url = match self.url {
            Some(given) => given,
            None => interactive::ask(
                Ask::text("URL").validate(|value: &String| validate::url_message(value)),
                reader,
                writer,
            )?,
        };
        let event_pattern = match self.event_pattern {
            Some(given) => given,
            None => interactive::ask(
                Ask::text("Event pattern")
                    .validate(|value: &String| validate::event_pattern_message(value)),
                reader,
                writer,
            )?,
        };
        Ok((name, url, event_pattern))
    }
}
