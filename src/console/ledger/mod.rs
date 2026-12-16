//! Console commands for reading the ledger. Nothing in here writes to it.

use laravel::console::{Choice, Console, command};
use laravel::time::{Dates, Timestamp};
use serde_json::Value;

use crate::models::LedgerEntry;

use crate::console::error;
mod follow;
pub mod history;
pub mod list;
pub mod summary;
pub mod view;

/// Browse the ledger.
#[command("ledger")]
pub async fn ledger(
    #[arg(required = false)] subcommand: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let subcommand = match subcommand.as_deref() {
            Some(subcommand) => subcommand,
            None => {
                console
                    .choice(
                        "Please select a subcommand:",
                        [
                            Choice::new("list", "List and filter ledger entries"),
                            Choice::new("view", "View one ledger entry"),
                            Choice::new("history", "Show everything that happened to a record"),
                            Choice::new("summary", "Summarize recent activity"),
                        ],
                    )
                    .await?
            }
        };

        match subcommand {
            "list" => list::show(list::ListOptions::default(), console).await?,
            "view" => error::propagate(view::view_ledger(None, json, console).await?)?,
            "history" => error::propagate(history::ledger_history(None, 100, json, console).await?)?,
            "summary" => error::propagate(summary::ledger_summary(String::from("7d"), json, console).await?)?,
            _ => console.error("Invalid subcommand provided."),
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

pub(super) fn short_id(entry: &LedgerEntry) -> String {
    entry.id.to_string().chars().take(8).collect()
}

pub(super) fn exact_time(when: &Timestamp) -> String {
    when.format("%Y-%m-%d %H:%M:%S UTC")
}

pub(super) fn json_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::from("null"),
        other => other.to_string(),
    }
}
