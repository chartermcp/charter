use laravel::console::{Console, command};
use laravel::db;
use laravel::str::Uuid;
use laravel::time::Dates;
use serde_json::Value;

use super::{exact_time, json_text, short_id};
use crate::console::picker::{Entry, pick};
use crate::models::LedgerEntry;

/// View one ledger entry in full.
#[command("ledger:view")]
pub async fn view_ledger(
    /// The entry id, or the first characters of it.
    #[arg(required = false)]
    id: Option<String>,
    /// Print the entry as JSON.
    #[arg(long)]
    json: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let entry = match id {
        Some(id) => find_by_prefix(&id).await?,
        None => {
            let Some(entry) = pick_recent(console).await? else {
                return Ok(());
            };

            entry
        }
    };

    if json {
        console.line(serde_json::to_string_pretty(&entry)?);
        return Ok(());
    }

    print_details(console, &entry);
    print_data(console, &entry.data);

    Ok(())
}

async fn find_by_prefix(prefix: &str) -> laravel::Result<LedgerEntry> {
    let prefix = prefix.trim().to_lowercase();

    if prefix.is_empty() || !prefix.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(laravel::Error::msg(format!("`{prefix}` is not a ledger entry id")));
    }

    let pattern = format!("{prefix}%");
    let mut matches = LedgerEntry::query()
        .filter(db::raw!("id::text like {pattern}"))
        .limit(2)
        .get()
        .await?;

    match matches.len() {
        0 => Err(laravel::Error::msg(format!("no ledger entry starts with `{prefix}`"))),
        1 => Ok(matches.remove(0)),
        _ => Err(laravel::Error::msg(format!(
            "more than one ledger entry starts with `{prefix}`: use more characters"
        ))),
    }
}

async fn pick_recent(console: &mut Console) -> laravel::Result<Option<LedgerEntry>> {
    let recent = LedgerEntry::query()
        .order_by(LedgerEntry::occurred_at.desc())
        .order_by(LedgerEntry::id.desc())
        .limit(25)
        .get()
        .await?;

    if recent.is_empty() {
        console.info("The ledger is empty.");
        return Ok(None);
    }

    let entries = recent.iter().map(|entry| {
        Entry::labeled(
            entry.id,
            format!(
                "{}  {}  {}  {}  {}",
                short_id(entry),
                entry.occurred_at.compact_for_humans(),
                entry.actor_label(),
                entry.action,
                entry.object_label()
            ),
        )
    });
    let id: Uuid = pick(console, "Which entry would you like to view?", "entry", entries).await?;

    Ok(recent.into_iter().find(|entry| entry.id == id))
}

fn print_details(console: &mut Console, entry: &LedgerEntry) {
    let subject_roles = entry
        .subject
        .as_ref()
        .and_then(|subject| subject["roles"].as_array())
        .map(|roles| roles.iter().map(json_text).collect::<Vec<_>>().join(", "))
        .filter(|roles| !roles.is_empty());

    let actor = subject_roles.map_or_else(
        || entry.actor_label(),
        |roles| format!("{} (roles: {roles})", entry.actor_label()),
    );

    let source = entry.context["os_user"].as_str().map_or_else(
        || entry.source(),
        |os_user| format!("{} (os user: {os_user})", entry.source()),
    );

    let object = entry.object.as_ref().map_or_else(String::new, |object| {
        format!("{} (id: {})", entry.object_label(), json_text(&object["id"]))
    });

    let scope = entry
        .scope
        .as_ref()
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(key, value)| format!("{key}={}", json_text(value)))
        .collect::<Vec<_>>()
        .join("\n");

    let mut rows = vec![
        [String::from("Entry"), entry.id.to_string()],
        [String::from("Action"), entry.action.clone()],
        [
            String::from("When"),
            format!(
                "{} ({})",
                exact_time(&entry.occurred_at),
                entry.occurred_at.for_humans()
            ),
        ],
        [String::from("Actor"), actor],
        [String::from("Source"), source],
        [String::from("Object"), object],
        [String::from("Scope"), scope],
    ];

    if let Some(key) = &entry.idempotency_key {
        rows.push([String::from("Idempotency key"), key.clone()]);
    }

    console.table(["", ""], rows);
}

fn print_data(console: &mut Console, data: &Value) {
    if let Some(changes) = data.get("changes").and_then(Value::as_object) {
        console.table(
            ["Column", "Old", "New"],
            changes
                .iter()
                .map(|(column, change)| [column.clone(), json_text(&change["old"]), json_text(&change["new"])]),
        );
        return;
    }

    let fields = data.get("attributes").unwrap_or(data);

    if let Some(fields) = fields.as_object().filter(|fields| !fields.is_empty()) {
        console.table(
            ["Attribute", "Value"],
            fields.iter().map(|(key, value)| [key.clone(), json_text(value)]),
        );
    }
}
