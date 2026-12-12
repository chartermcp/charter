use std::collections::HashMap;
use std::time::Duration;

use laravel::console::Console;
use laravel::db::Condition;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};

use super::{exact_time, short_id};
use crate::models::LedgerEntry;

/// Entries written by a transaction that commits late still show up if they are this recent.
const LATE_COMMIT_WINDOW_SECONDS: i64 = 30;

/// How `ledger:list --follow` behaves.
pub(super) struct Follow {
    pub backlog: u64,
    pub json: bool,
    pub poll: Duration,
    /// Stop after this many polls. Only tests set it.
    pub polls: Option<u64>,
}

/// Print the latest matching entries, then keep printing new ones as they are written.
pub(super) async fn follow(console: &mut Console, condition: Condition, options: Follow) -> laravel::Result<()> {
    let mut backlog = LedgerEntry::query()
        .filter(condition.clone())
        .order_by(LedgerEntry::occurred_at.desc())
        .order_by(LedgerEntry::id.desc())
        .limit(options.backlog)
        .get()
        .await?;
    backlog.reverse();

    console.info("Following the ledger. Press Ctrl-C to stop.");

    let mut cursor = backlog
        .last()
        .map_or_else(|| laravel::now().timestamp(), |entry| entry.occurred_at);
    let mut seen = HashMap::<Uuid, Timestamp>::new();

    for entry in &backlog {
        print_entry(console, entry, options.json)?;
        seen.insert(entry.id, entry.occurred_at);
    }

    let mut polled = 0;

    while options.polls.is_none_or(|polls| polled < polls) {
        tokio::time::sleep(options.poll).await;
        polled += 1;

        let window = cursor.minus(LATE_COMMIT_WINDOW_SECONDS.seconds());
        let fresh = LedgerEntry::query()
            .filter(condition.clone() & LedgerEntry::occurred_at.ge(window))
            .order_by(LedgerEntry::occurred_at.asc())
            .order_by(LedgerEntry::id.asc())
            .get()
            .await?;

        for entry in fresh {
            if seen.insert(entry.id, entry.occurred_at).is_none() {
                print_entry(console, &entry, options.json)?;
            }

            if entry.occurred_at > cursor {
                cursor = entry.occurred_at;
            }
        }

        let oldest = cursor.minus(LATE_COMMIT_WINDOW_SECONDS.seconds());
        seen.retain(|_, occurred_at| *occurred_at >= oldest);
    }

    Ok(())
}

/// One line per entry, so the feed reads like `tail -f`. JSON mode prints one object per line.
fn print_entry(console: &mut Console, entry: &LedgerEntry, json: bool) -> laravel::Result<()> {
    if json {
        console.line(serde_json::to_string(entry)?);
        return Ok(());
    }

    let line = [
        exact_time(&entry.occurred_at),
        entry.actor_label(),
        entry.action.clone(),
        entry.object_label(),
        entry.summary(),
        short_id(entry),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("  ");

    console.line(line);

    Ok(())
}
