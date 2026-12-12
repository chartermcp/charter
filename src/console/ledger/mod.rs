//! Console commands for reading the ledger. Nothing in here writes to it.

use laravel::console::{Choice, Console, command};
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::Value;

use crate::models::LedgerEntry;

mod follow;
pub mod history;
pub mod list;
pub mod summary;
pub mod view;

/// Browse the ledger.
#[command("ledger")]
pub async fn ledger(#[arg(required = false)] subcommand: Option<String>, console: &mut Console) -> laravel::Result<()> {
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
        "view" => view::view_ledger(None, false, console).await?,
        "history" => history::ledger_history(None, 100, console).await?,
        "summary" => summary::ledger_summary(String::from("7d"), console).await?,
        _ => console.error("Invalid subcommand provided."),
    }

    Ok(())
}

/// Read `30m`, `2h`, `7d`, `2w`, a date (`2026-12-01`) or a timestamp. A bare date means the start of
/// that day, or the end of it when `end_of_day` is set.
pub(super) fn parse_when(raw: &str, end_of_day: bool) -> laravel::Result<Timestamp> {
    let raw = raw.trim();
    let invalid = || {
        laravel::Error::msg(format!(
            "`{raw}` is not a time: use 30m, 2h, 7d, 2w, a date or a timestamp"
        ))
    };

    if let Some((amount, unit)) = raw.split_at_checked(raw.len().saturating_sub(1))
        && let Ok(amount) = amount.parse::<i64>()
    {
        let now = laravel::now().timestamp();

        return match unit {
            "m" => Ok(now.minus(amount.minutes())),
            "h" => Ok(now.minus(amount.hours())),
            "d" => Ok(now.minus(amount.days())),
            "w" => Ok(now.minus(amount.weeks())),
            _ => Err(invalid()),
        };
    }

    if raw.len() == 10 {
        let start: Timestamp = format!("{raw}T00:00:00Z").parse().map_err(|_| invalid())?;

        return Ok(if end_of_day { start.plus(1.days()) } else { start });
    }

    raw.parse().map_err(|_| invalid())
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
