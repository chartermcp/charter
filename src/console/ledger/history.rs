use std::collections::BTreeMap;

use laravel::console::{Console, command};

use super::list::print_entries;
use crate::models::{LedgerEntry, LedgerFilter};

/// Show everything that ever happened to one record, oldest first.
#[command("ledger:history")]
pub async fn ledger_history(
    /// The record, as `role:editor`, `user:ada@example.com` or an id.
    #[arg(required = false)]
    object: Option<String>,
    /// How many of the latest entries to show.
    #[arg(long, default_value_t = 100)]
    limit: u64,
    console: &mut Console,
) -> laravel::Result<()> {
    let raw = match object {
        Some(object) => object,
        None => {
            console
                .ask("Which record? (e.g. role:editor, user:ada@example.com, or an id)")
                .required(true)
                .await?
        }
    };

    let record = resolve(&raw).await?;

    let filter = LedgerFilter {
        scope: vec![(format!("{}_id", record.kind), record.id)],
        ..LedgerFilter::default()
    };

    let mut entries = LedgerEntry::query()
        .filter(filter.condition())
        .order_by(LedgerEntry::occurred_at.desc())
        .order_by(LedgerEntry::id.desc())
        .limit(limit)
        .get()
        .await?;
    entries.reverse();

    console.info(format!(
        "{} ledger entries involving {}:{}.",
        entries.len(),
        record.kind,
        record.label
    ));
    print_entries(console, &entries);

    Ok(())
}

/// A record the ledger has entries about.
struct Record {
    kind: String,
    id: String,
    label: String,
}

/// Find the one record the user means.
async fn resolve(raw: &str) -> laravel::Result<Record> {
    let (kind, name) = match raw.split_once(':') {
        Some((kind, name)) => (Some(kind.to_lowercase()), name),
        None => (None, raw),
    };

    let filter = LedgerFilter {
        object_type: kind,
        object: Some(name.trim().to_string()),
        ..LedgerFilter::default()
    };

    let matches = LedgerEntry::query()
        .filter(filter.condition())
        .order_by(LedgerEntry::occurred_at.desc())
        .limit(200)
        .get()
        .await?;

    let mut records = BTreeMap::new();

    for object in matches.iter().filter_map(|entry| entry.object.as_ref()) {
        let kind = object["type"].as_str().unwrap_or_default();
        let id = object["id"].as_str().unwrap_or_default();
        let label = object["label"].as_str().unwrap_or(id);

        records.entry((kind, id)).or_insert(label);
    }

    let mut records = records.into_iter();

    match (records.next(), records.next()) {
        (None, _) => Err(laravel::Error::msg(format!("no ledger entries found for `{raw}`"))),
        (Some(((kind, id), label)), None) => Ok(Record {
            kind: kind.to_string(),
            id: id.to_string(),
            label: label.to_string(),
        }),
        (Some(first), Some(second)) => {
            let candidates = [first, second]
                .into_iter()
                .chain(records)
                .map(|((kind, id), label)| format!("{label} (use `{kind}:{id}`)"))
                .collect::<Vec<_>>()
                .join(", ");

            Err(laravel::Error::msg(format!(
                "`{raw}` matches more than one record: {candidates}"
            )))
        }
    }
}
