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

const ACTOR_KEY: &str = "ledger.actor";
const SOURCE_KEY: &str = "ledger.source";
const MUTE_KEY: &str = "ledger.mute";
const REDACTED: &str = "[redacted]";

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
pub enum RecordChange {
    Created,
    Updated,
    Deleted,
}

impl RecordChange {
    const fn verb(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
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
    let roles = user
        .live_roles()
        .await?
        .into_iter()
        .map(|role| role.name)
        .collect::<Vec<_>>();

    context::add_hidden(
        ACTOR_KEY,
        json!({
            "type": User::TYPE,
            "id": user.ledger_id(),
            "email": user.email,
            "label": user.ledger_label(),
            "roles": roles,
        }),
    );

    Ok(())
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
    crate::support::webhooks::fanout(&recorded).await;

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
/// object label and `scope.resource`; secret-looking attributes are redacted.
pub async fn record_change(
    change: RecordChange,
    resource: &ResourceDef,
    record_id: Uuid,
    attributes: &Map<String, Value>,
) -> laravel::Result<()> {
    let id = record_id.to_string();
    let entry = Entry::new(format!("record.{}", change.verb()))
        .object(json!({ "type": "record", "id": id, "label": resource.name }))
        .scoped("record_id", &id)
        .scoped("resource", &resource.name)
        .scoped("resource_id", resource.id.to_string())
        .data(json!({
            "resource": resource.name,
            "attributes": redact_attributes(resource, attributes),
        }));

    record(entry).await?;

    Ok(())
}

fn redact_attributes(resource: &ResourceDef, attributes: &Map<String, Value>) -> Value {
    let mut public = Map::new();

    for (name, value) in attributes {
        let stored = if resource.field(name).is_some_and(|field| field.sensitive) || is_secret_attribute(name) {
            json!(REDACTED)
        } else {
            value.clone()
        };
        public.insert(name.clone(), stored);
    }

    Value::Object(public)
}

fn is_secret_attribute(name: &str) -> bool {
    let name = name.to_ascii_lowercase();

    name == "password"
        || name == "secret"
        || name == "token"
        || name.contains("password")
        || name.contains("secret")
        || name.ends_with("_token")
        || name.ends_with("api_key")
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
