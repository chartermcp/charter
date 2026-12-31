//! Stored Assistant conversations, limited to the identity that owns them.

use laravel::ai::{Message, Participant};
use laravel::db::{self, col};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

use super::identity::Identity;
use super::metrics;
use super::trail::{self, ConversationMessage, StoredMessage};

const MAX_TITLE_CHARS: usize = 100;

#[derive(Debug, db::FromRow)]
struct ConversationRow {
    id: String,
    title: String,
    meta: Option<String>,
    updated_at: Timestamp,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummary {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub key_id: Option<String>,
    pub key_source: Option<String>,
    pub provider: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConversationDetail {
    pub id: String,
    pub title: String,
    pub messages: Vec<ConversationMessage>,
}

#[derive(Clone, Debug, Default)]
pub struct RememberedSelection {
    pub key_id: Option<Uuid>,
    pub provider: Option<String>,
}

fn meta_value(meta: Option<&str>) -> Value {
    meta.and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(Value::Null)
}

fn meta_string(meta: &Value, key: &str) -> Option<String> {
    meta.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub async fn list(owner: &Identity) -> laravel::Result<Vec<ConversationSummary>> {
    let (participant_type, participant_id) = owner.participant_identity();

    let rows = db::table("agent_conversations")
        .select(["id", "title", "meta", "updated_at"])
        .filter(col("participant_type").eq(participant_type))
        .filter(col("participant_id").eq(participant_id))
        .order_by(col("updated_at").desc())
        .order_by(col("id").desc())
        .get::<ConversationRow>()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| {
            let meta = meta_value(row.meta.as_deref());

            ConversationSummary {
                id: row.id,
                title: row.title,
                updated_at: row.updated_at.to_string(),
                key_id: meta_string(&meta, "key_id"),
                key_source: meta_string(&meta, "key_source"),
                provider: meta_string(&meta, "provider"),
            }
        })
        .collect())
}

/// Save an empty conversation, so its id is known before the first run starts.
///
/// The SDK creates one by itself, but only reports the id once a run finishes.
pub async fn start(owner: &Identity, prompt: &str, meta: &Value) -> laravel::Result<String> {
    let (participant_type, participant_id) = owner.participant_identity();
    let id = laravel::str::uuid7().to_string();
    let now = laravel::now();

    db::table("agent_conversations")
        .insert(db::values! {
            id: id.as_str(),
            participant_type: participant_type,
            participant_id: participant_id,
            title: prompt.chars().take(MAX_TITLE_CHARS).collect::<String>(),
            meta: meta.to_string(),
            created_at: now.clone(),
            updated_at: now,
        })
        .await?;

    Ok(id)
}

async fn owned_row(owner: &Identity, id: &str) -> laravel::Result<Option<ConversationRow>> {
    let (participant_type, participant_id) = owner.participant_identity();

    db::table("agent_conversations")
        .select(["id", "title", "meta", "updated_at"])
        .filter(col("id").eq(id))
        .filter(col("participant_type").eq(participant_type))
        .filter(col("participant_id").eq(participant_id))
        .first::<ConversationRow>()
        .await
}

pub async fn find(owner: &Identity, id: &str) -> laravel::Result<Option<ConversationDetail>> {
    let Some(row) = owned_row(owner, id).await? else {
        return Ok(None);
    };

    Ok(Some(ConversationDetail {
        id: row.id,
        title: row.title,
        messages: trail::messages(stored_messages(id).await?),
    }))
}

async fn stored_messages(id: &str) -> laravel::Result<Vec<StoredMessage>> {
    db::table("agent_conversation_messages")
        .select(["id", "role", "content", "status", "payload", "created_at"])
        .filter(col("conversation_id").eq(id))
        .order_by(col("id").asc())
        .get::<StoredMessage>()
        .await
}

/// Answer the tool calls a stopped run left open, so a provider accepts the history on the next
/// prompt.
pub async fn close_stopped_run(owner: &Identity, id: &str) -> laravel::Result<()> {
    if owned_row(owner, id).await?.is_none() {
        return Ok(());
    }

    let rows = stored_messages(id).await?;
    let results = trail::unanswered_results(&rows);

    if results.is_empty() {
        return Ok(());
    }

    let agent: Option<String> = db::table("agent_conversation_messages")
        .select(["agent"])
        .filter(col("conversation_id").eq(id))
        .order_by(col("id").desc())
        .limit(1)
        .pluck(col("agent"))
        .await?
        .into_iter()
        .next();

    db::table("agent_conversation_messages")
        .insert(db::values! {
            conversation_id: id,
            agent: agent.unwrap_or_default(),
            role: "tool",
            status: "completed",
            content: "",
            payload: serde_json::to_string(&Message::tool_results(results))?,
            created_at: laravel::now(),
        })
        .await?;

    Ok(())
}

/// The conversation a run created, found by the `run_id` in its metadata.
pub async fn created_by_run(owner: &Identity, run_id: Uuid) -> laravel::Result<Option<String>> {
    let (participant_type, participant_id) = owner.participant_identity();
    let run_id = run_id.to_string();

    Ok(db::table("agent_conversations")
        .select(["id", "title", "meta", "updated_at"])
        .filter(col("participant_type").eq(participant_type))
        .filter(col("participant_id").eq(participant_id))
        .order_by(col("updated_at").desc())
        .get::<ConversationRow>()
        .await?
        .into_iter()
        .find(|row| meta_string(&meta_value(row.meta.as_deref()), "run_id").as_ref() == Some(&run_id))
        .map(|row| row.id))
}

/// Mark the run started with this `run_id` as stopped by the owner. Returns false when the
/// conversation holds no such run.
///
/// Only the prompt is marked, so a run that still managed to answer stays completed.
pub async fn stop_run(owner: &Identity, id: &str, run_id: Uuid) -> laravel::Result<bool> {
    if owned_row(owner, id).await?.is_none() {
        return Ok(false);
    }

    let wanted = run_id.to_string();
    let prompts: Vec<(i64, Option<String>)> = db::table("agent_conversation_messages")
        .select(["id", "meta"])
        .filter(col("conversation_id").eq(id))
        .filter(col("role").eq("user"))
        .order_by(col("id").desc())
        .get()
        .await?;
    let prompt = prompts
        .into_iter()
        .find(|(_, meta)| meta_string(&meta_value(meta.as_deref()), "run_id").as_ref() == Some(&wanted));

    let Some((prompt, _)) = prompt else {
        return Ok(false);
    };

    db::table("agent_conversation_messages")
        .filter(col("id").eq(prompt))
        .update(db::values! { status: trail::STOPPED })
        .await?;
    metrics::request_stop(id, run_id).await;

    Ok(true)
}

pub async fn remembered(owner: &Identity, id: &str) -> laravel::Result<Option<RememberedSelection>> {
    let Some(row) = owned_row(owner, id).await? else {
        return Ok(None);
    };

    let meta = meta_value(row.meta.as_deref());

    Ok(Some(RememberedSelection {
        key_id: meta_string(&meta, "key_id").and_then(|id| id.parse().ok()),
        provider: meta_string(&meta, "provider"),
    }))
}

/// Delete one of the owner's conversations and its messages. Returns false when they own no
/// conversation with that id.
pub async fn delete(owner: &Identity, id: &str) -> laravel::Result<bool> {
    if owned_row(owner, id).await?.is_none() {
        return Ok(false);
    }

    db::transaction(async |_| {
        db::table("agent_conversation_messages")
            .filter(col("conversation_id").eq(id))
            .delete()
            .await?;

        db::table("agent_conversations")
            .filter(col("id").eq(id))
            .delete()
            .await?;

        Ok::<(), laravel::Error>(())
    })
    .await?;

    Ok(true)
}
