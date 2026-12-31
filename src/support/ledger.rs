//! Append-only ledger shared by the console, the API and the MCP server.
//!
//! Model writes reach the log through the `Created`, `Updated` and `Deleted` events the framework
//! dispatches for every model instance write, so entry points need no ledger code of their own.
//! Writes that skip those events call [`record_link`] for pivot rows and [`record_change`] for
//! dynamic resource records.

use laravel::context;
use laravel::event::{Dispatcher, Event};
use laravel::model::{Created, Deleted, Model, Updated, create};
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::models::{AccessToken, AiProviderKey, Field, LedgerEntry, Permission, Resource, Role, User, Webhook};
use crate::support::registry::ResourceDef;
use crate::support::sensitive;

const ACTOR_KEY: &str = "ledger.actor";
const SOURCE_KEY: &str = "ledger.source";
const MUTE_KEY: &str = "ledger.mute";
/// What the ledger stores in place of a secret value.
pub const REDACTED: &str = "[redacted]";

/// A model whose writes are recorded in the ledger.
pub trait Ledgered: Model + Serialize {
    /// The record type shown to users and used as the action prefix, such as `role`.
    const TYPE: &'static str;

    /// Columns whose values must never reach the log.
    const HIDDEN: &'static [&'static str] = &[];

    fn ledger_id(&self) -> String;

    fn ledger_label(&self) -> String;

    /// Ids of related records, so the entry shows up when browsing those records.
    fn ledger_related(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }
}

/// The entry point a write came from. The console is the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Cli,
    Api,
    Mcp,
    Console,
}

/// A pivot-row change that has no model event of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Assigned,
    Revoked,
    Attached,
    Detached,
    BindingUpdated,
}

impl Link {
    const fn verb(self) -> &'static str {
        match self {
            Self::Assigned => "assigned",
            Self::Revoked => "revoked",
            Self::Attached => "attached",
            Self::Detached => "detached",
            Self::BindingUpdated => "binding_updated",
        }
    }
}

/// A create, update or soft-delete of a dynamic resource record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordChange<'a> {
    Created,
    /// Carries the stored fields before and after the write, which are diffed into `changes`.
    Updated {
        before: &'a Map<String, Value>,
        after: &'a Map<String, Value>,
    },
    Deleted,
}

impl RecordChange<'_> {
    const fn verb(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated { .. } => "updated",
            Self::Deleted => "deleted",
        }
    }
}

/// An entry to append. The actor, source and time are filled in by [`record`].
#[must_use = "an entry is only recorded by passing it to `record`"]
pub struct Entry {
    action: String,
    object: Option<Value>,
    scope: Map<String, Value>,
    data: Value,
}

impl Entry {
    pub fn new(action: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            object: None,
            scope: Map::new(),
            data: json!({}),
        }
    }

    pub fn about<M: Ledgered>(mut self, model: &M) -> Self {
        self.object = Some(object_of(model));
        self.scope.extend(scope_of(model));
        self
    }

    pub fn scoped_to<M: Ledgered>(mut self, model: &M) -> Self {
        self.scope.extend(scope_of(model));
        self
    }

    pub fn data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }

    pub fn object(mut self, object: Value) -> Self {
        self.object = Some(object);
        self
    }

    pub fn scoped(mut self, key: impl Into<String>, id: impl Into<String>) -> Self {
        self.scope.insert(key.into(), Value::String(id.into()));
        self
    }
}

/// Register the ledger listeners for every ledgered model.
pub fn register(events: &mut Dispatcher) {
    register_model::<User>(events);
    register_model::<Role>(events);
    register_model::<Resource>(events);
    register_model::<Field>(events);
    register_model::<Permission>(events);
    register_model::<AccessToken>(events);
    register_model::<AiProviderKey>(events);
    register_model::<Webhook>(events);
}

fn register_model<M: Ledgered>(events: &mut Dispatcher) {
    events.listen_at_dispatch(created::<M>);
    events.listen_at_dispatch(updated::<M>);
    events.listen_at_dispatch(deleted::<M>);
}

/// Attribute the rest of this request or command to `user`.
pub async fn acting_as(user: &User) -> laravel::Result<()> {
    acting_as_with_roles(user, &user.live_roles().await?);
    Ok(())
}

/// [`acting_as`] with the user's live roles already loaded.
pub fn acting_as_with_roles(user: &User, roles: &[Role]) {
    acting_as_user(user.id, &user.email, roles);
}

/// [`acting_as`] for a user known only by id and email, such as one about to be created.
pub fn acting_as_user(id: Uuid, email: &str, roles: &[Role]) {
    let roles = roles.iter().map(|role| role.name.as_str()).collect::<Vec<_>>();

    context::add_hidden(
        ACTOR_KEY,
        json!({
            "type": User::TYPE,
            "id": id.to_string(),
            "email": email,
            "label": email,
            "roles": roles,
        }),
    );
}

/// Name the entry point for the rest of this request.
pub fn source(source: Source) {
    context::add_hidden(SOURCE_KEY, source);
}

/// Skips later link entries in this request or seed.
pub fn mute() {
    context::add_hidden(MUTE_KEY, true);
}

fn is_muted() -> bool {
    context::get_hidden::<bool>(MUTE_KEY).unwrap_or(false)
}

/// Append an entry, attributed to the current actor when there is one.
pub async fn record(entry: Entry) -> laravel::Result<LedgerEntry> {
    let scope = (!entry.scope.is_empty()).then(|| Value::Object(entry.scope));

    let recorded = create!(LedgerEntry {
        action: entry.action,
        subject: context::get_hidden::<Value>(ACTOR_KEY),
        object: entry.object,
        scope: scope,
        data: entry.data,
        context: current_context(),
        idempotency_key: None::<String>,
        occurred_at: laravel::now(),
        created_at: laravel::now(),
    })
    .quietly()
    .await?;

    log_recorded(&recorded);

    let entry = recorded.clone();
    let deferred = laravel::db::after_commit(async move || {
        crate::support::webhooks::fanout(&entry).await;
        Ok(())
    })
    .await;
    if let Err(error) = deferred {
        tracing::error!(
            ledger.entry_id = %recorded.id,
            ledger.action = %recorded.action,
            %error,
            "could not enqueue webhook deliveries"
        );
    }

    Ok(recorded)
}

/// Tie the audit entry to the trace of the command or request that wrote it. Only ids and the
/// action are logged: labels, emails and the entry's data can hold personal or secret values.
fn log_recorded(entry: &LedgerEntry) {
    tracing::info!(
        ledger.entry_id = %entry.id,
        ledger.action = %entry.action,
        ledger.source = entry.context["source"].as_str().unwrap_or("cli"),
        object.type = str_at(entry.object.as_ref(), "type"),
        object.id = str_at(entry.object.as_ref(), "id"),
        actor.id = str_at(entry.subject.as_ref(), "id"),
        "Ledger entry recorded",
    );
}

fn str_at<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a str> {
    value?.get(key)?.as_str()
}

/// Record a write to a resource record that skipped model events.
///
/// Actions are `record.created`, `record.updated` and `record.deleted`. The resource name is the
/// object label and `scope.resource`; sensitive and secret-looking attributes are redacted.
/// Updates also carry `changes`, the `{old, new}` of each field whose value changed.
pub async fn record_change(
    change: RecordChange<'_>,
    resource: &ResourceDef,
    record_id: Uuid,
    attributes: &Map<String, Value>,
) -> laravel::Result<()> {
    let id = record_id.to_string();
    let mut data = json!({
        "resource": resource.name,
        "attributes": redact_attributes(resource, attributes),
    });
    if let RecordChange::Updated { before, after } = change {
        data["changes"] = Value::Object(attribute_changes(resource, before, after));
    }

    let entry = Entry::new(format!("record.{}", change.verb()))
        .object(json!({ "type": "record", "id": id, "label": resource.name }))
        .scoped("record_id", &id)
        .scoped("resource", &resource.name)
        .scoped("resource_id", resource.id.to_string())
        .data(data);

    record(entry).await?;

    Ok(())
}

fn redact_attributes(resource: &ResourceDef, attributes: &Map<String, Value>) -> Value {
    let mut public = Map::new();

    for (name, value) in attributes {
        let stored = if is_sensitive(resource, name) || is_secret_attribute(name) {
            json!(REDACTED)
        } else {
            value.clone()
        };
        public.insert(name.clone(), stored);
    }

    Value::Object(public)
}

fn attribute_changes(
    resource: &ResourceDef,
    before: &Map<String, Value>,
    after: &Map<String, Value>,
) -> Map<String, Value> {
    let mut changes = Map::new();

    for (name, new) in after {
        let old = before.get(name).unwrap_or(&Value::Null);
        if old == new {
            continue;
        }

        let sensitive = is_sensitive(resource, name);
        if sensitive && sensitive::is_same_value(old, new) {
            continue;
        }

        let change = if sensitive || is_secret_attribute(name) {
            json!({ "old": REDACTED, "new": REDACTED })
        } else {
            json!({ "old": old, "new": new })
        };
        changes.insert(name.clone(), change);
    }

    changes
}

fn is_sensitive(resource: &ResourceDef, name: &str) -> bool {
    resource.field(name).is_some_and(|field| field.sensitive)
}

/// Whether a record attribute's name suggests a secret whose value must stay out of the ledger.
/// `token` and `api key` match as whole words, in snake_case or camelCase, so `tokenizer` does not.
/// Quantity names such as `max_tokens` and `token_count` stay visible.
#[must_use]
fn is_secret_attribute(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.contains("password") || lower.contains("secret") {
        return true;
    }

    let mut words = words_of(name);
    for word in &mut words {
        let len = word.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        word.truncate(len);
    }

    let api_key = words
        .iter()
        .any(|word| word.ends_with("apikey") || word.ends_with("apikeys"))
        || words
            .windows(2)
            .any(|pair| pair[0].ends_with("api") && matches!(pair[1].as_str(), "key" | "keys"));
    if api_key {
        return true;
    }

    let names_a_token = words
        .iter()
        .any(|word| word.ends_with("token") || word.ends_with("tokens"));
    names_a_token && !is_token_quantity(&words)
}

/// Limits, counts, and rates that happen to contain `token` are not credentials.
fn is_token_quantity(words: &[String]) -> bool {
    words.iter().any(|word| {
        matches!(
            word.as_str(),
            "max"
                | "min"
                | "count"
                | "counts"
                | "limit"
                | "limits"
                | "total"
                | "totals"
                | "num"
                | "nums"
                | "number"
                | "numbers"
                | "remaining"
                | "available"
                | "used"
                | "unused"
                | "allowed"
                | "quota"
                | "quotas"
                | "rate"
                | "rates"
                | "ttl"
                | "expiry"
                | "expiration"
                | "timeout"
                | "timeouts"
                | "budget"
                | "budgets"
                | "per"
        )
    })
}

/// The lowercase words of an identifier: `APIKey_value` is `api`, `key`, `value`.
fn words_of(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut previous = None;
    let mut chars = name.chars().peekable();

    while let Some(c) = chars.next() {
        if !c.is_ascii_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            previous = Some(c);
            continue;
        }

        if c.is_ascii_uppercase() && !word.is_empty() {
            let ends_acronym = previous.is_some_and(|prev| prev.is_ascii_uppercase())
                && chars.peek().is_some_and(char::is_ascii_lowercase);
            if previous.is_none_or(|prev| !prev.is_ascii_uppercase()) || ends_acronym {
                words.push(std::mem::take(&mut word));
            }
        }

        word.push(c.to_ascii_lowercase());
        previous = Some(c);
    }

    if !word.is_empty() {
        words.push(word);
    }

    words
}

/// Record that `right` was linked to or unlinked from `left`, such as a role assigned to a user.
pub async fn record_link<L: Ledgered, R: Ledgered>(link: Link, left: &L, right: &R) -> laravel::Result<()> {
    if is_muted() {
        return Ok(());
    }

    let entry = Entry::new(format!("{}.{}", L::TYPE, link.verb()))
        .about(left)
        .scoped_to(right)
        .data(json!({ L::TYPE: left.ledger_label(), R::TYPE: right.ledger_label() }));

    record(entry).await?;

    Ok(())
}

async fn created<M: Ledgered>(event: Event<Created<M>>) -> laravel::Result<()> {
    let entry = Entry::new(format!("{}.created", M::TYPE))
        .about(&event.model)
        .data(json!({ "attributes": attributes(&event.model)? }));

    record(entry).await?;

    Ok(())
}

async fn deleted<M: Ledgered>(event: Event<Deleted<M>>) -> laravel::Result<()> {
    let entry = Entry::new(format!("{}.deleted", M::TYPE))
        .about(&event.model)
        .data(json!({ "attributes": attributes(&event.model)? }));

    record(entry).await?;

    Ok(())
}

async fn updated<M: Ledgered>(event: Event<Updated<M>>) -> laravel::Result<()> {
    let mut changes = Map::new();

    for change in &event.changes {
        if change.column == "updated_at" {
            continue;
        }

        let (old, new) = if M::HIDDEN.contains(&change.column) {
            (json!(REDACTED), json!(REDACTED))
        } else {
            (json_of(&change.old)?, json_of(&change.new)?)
        };

        changes.insert(change.column.to_string(), json!({ "old": old, "new": new }));
    }

    if changes.is_empty() {
        return Ok(());
    }

    let verb = match changes.get("deleted_at") {
        Some(change) if change["old"].is_null() => "deleted",
        Some(change) if change["new"].is_null() => "restored",
        _ => "updated",
    };

    let entry = Entry::new(format!("{}.{verb}", M::TYPE))
        .about(&event.model)
        .data(json!({ "changes": changes }));

    record(entry).await?;

    Ok(())
}

fn object_of<M: Ledgered>(model: &M) -> Value {
    json!({ "type": M::TYPE, "id": model.ledger_id(), "label": model.ledger_label() })
}

fn scope_of<M: Ledgered>(model: &M) -> Map<String, Value> {
    let own = (format!("{}_id", M::TYPE), model.ledger_id());

    std::iter::once(own)
        .chain(
            model
                .ledger_related()
                .into_iter()
                .map(|(key, id)| (key.to_string(), id)),
        )
        .map(|(key, id)| (key, Value::String(id)))
        .collect()
}

fn attributes<M: Ledgered>(model: &M) -> laravel::Result<Value> {
    let mut attributes = serde_json::to_value(model)?;

    if let Some(fields) = attributes.as_object_mut() {
        for column in M::HIDDEN {
            fields.remove(*column);
        }
    }

    Ok(attributes)
}

fn current_context() -> Value {
    let source = context::get_hidden::<Source>(SOURCE_KEY).unwrap_or(Source::Cli);

    if source != Source::Cli {
        return json!({ "source": source });
    }

    let os_user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).ok();

    json!({ "source": source, "os_user": os_user })
}

fn json_of(value: &laravel::db::Value<'_>) -> laravel::Result<Value> {
    use laravel::db::Value as Db;

    let json = match value {
        Db::Boolean(value) => serde_json::to_value(value),
        Db::SmallInteger(value) => serde_json::to_value(value),
        Db::Integer(value) => serde_json::to_value(value),
        Db::BigInteger(value) => serde_json::to_value(value),
        Db::UnsignedInteger(value) => serde_json::to_value(value),
        Db::Real(value) => serde_json::to_value(value),
        Db::Double(value) => serde_json::to_value(value),
        Db::Text(value) => serde_json::to_value(value),
        Db::Timestamp(value) => serde_json::to_value(value),
        Db::Uuid(value) => serde_json::to_value(value),
        Db::Json(value) => serde_json::to_value(value),
        other => Ok(Value::String(format!("{other:?}"))),
    };

    Ok(json?)
}

#[cfg(test)]
mod tests {
    use super::is_secret_attribute;

    #[test]
    fn secret_looking_names_are_recognized() {
        for name in [
            "password",
            "client_secret",
            "token",
            "access_token",
            "token_value",
            "accessToken",
            "accesstoken",
            "JWTToken",
            "refresh_tokens",
            "token2",
            "api_key",
            "stripe_api_key",
            "api_key_id",
            "apikey",
            "apiKey",
            "APIKey",
            "secret_token_2",
        ] {
            assert!(is_secret_attribute(name), "`{name}` should be redacted");
        }

        for name in [
            "title",
            "tokenizer",
            "tokenization",
            "keyboard",
            "monkey",
            "api",
            "api_version",
            "primary_key",
            "max_tokens",
            "token_count",
            "tokens_per_day",
            "maxTokens",
        ] {
            assert!(!is_secret_attribute(name), "`{name}` should stay visible");
        }
    }
}
