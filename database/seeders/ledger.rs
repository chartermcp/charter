use fastrand::Rng;
use laravel::db;
use laravel::db::seeder;
use laravel::str::uuid7;
use serde_json::{Value, json};

use crate::models::{LedgerEntry, User};

const ENTRY_COUNT: u64 = 303;
const HISTORY_SECONDS: u32 = 90 * 24 * 3600;
const SOURCES: [&str; 4] = ["console", "mcp", "cli", "api"];
const ACTIONS: [&str; 8] = [
    "user.created",
    "role.assigned",
    "token.created",
    "record.created",
    "record.updated",
    "field.attached",
    "resource.updated",
    "permission.updated",
];

/// Append audit rows across console, MCP, CLI, and API, dated across the last 90 days.
#[seeder]
pub async fn ledger() -> laravel::Result<()> {
    super::users().await?;

    if LedgerEntry::query().count().await? >= ENTRY_COUNT {
        return Ok(());
    }

    let actors = User::query().get().await?;
    if actors.is_empty() {
        return Err(laravel::Error::msg("users must be seeded before the ledger"));
    }

    let mut rng = Rng::with_seed(303);
    let already = LedgerEntry::query().count().await?;

    for index in already..ENTRY_COUNT {
        let slot = usize::try_from(index).map_err(|_| laravel::Error::msg("ledger index does not fit in usize"))?;
        let actor = &actors[slot % actors.len()];
        let source = SOURCES[slot % SOURCES.len()];
        let action = ACTIONS[slot % ACTIONS.len()];
        let age = if index < 14 {
            u32::try_from(index).expect("BUG: a day index below 14 fits in u32") * 24 * 3600 + rng.u32(1..12 * 3600)
        } else {
            rng.u32(1..=HISTORY_SECONDS)
        };

        insert(actor, action, source, age).await?;
    }

    Ok(())
}

async fn insert(actor: &User, action: &str, source: &str, age_seconds: u32) -> laravel::Result<()> {
    let subject = json!({
        "type": "user",
        "id": actor.id.to_string(),
        "email": actor.email,
        "label": actor.email,
    });
    let object = object_for(action);
    let data = summary_for(action);

    db::default_connection()?
        .query(
            "INSERT INTO _ledger_entries \
             (id, action, subject, object, scope, data, context, occurred_at, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, \
                     now() - make_interval(secs => $8), now() - make_interval(secs => $8))",
        )
        .bind(uuid7())
        .bind(action)
        .bind(subject)
        .bind(object)
        .bind(Value::Null)
        .bind(data)
        .bind(json!({ "source": source }))
        .bind(f64::from(age_seconds))
        .insert()
        .await?;

    Ok(())
}

fn object_for(action: &str) -> Value {
    match action {
        "field.attached" => json!({ "type": "field", "id": "status", "label": "status" }),
        "resource.updated" => json!({ "type": "resource", "id": "articles", "label": "articles" }),
        "record.created" | "record.updated" => json!({ "type": "record", "id": "articles", "label": "articles" }),
        "permission.updated" => json!({ "type": "permission", "id": "articles", "label": "articles read" }),
        "role.assigned" => json!({ "type": "role", "id": "editor", "label": "editor" }),
        "token.created" => json!({ "type": "token", "id": "api", "label": "api" }),
        "user.created" => json!({ "type": "user", "id": "seeded", "label": "seeded user" }),
        _ => json!({ "type": "record", "id": "articles", "label": "articles" }),
    }
}

fn summary_for(action: &str) -> Value {
    match action {
        "role.assigned" => json!({ "role": "editor", "user": "seeded" }),
        "record.updated" => json!({
            "resource": "articles",
            "attributes": { "status": "published" },
            "changes": { "status": { "old": "draft", "new": "published" } },
        }),
        "field.attached" => json!({ "field": "status", "resource": "articles" }),
        _ => json!({}),
    }
}
