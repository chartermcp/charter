use laravel::db::{self, Condition, Value as DbValue, col};
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::ledger::REDACTED;

/// One immutable entry in the ledger.
///
/// Rows are only ever inserted, by `support::ledger`. The database rejects updates, deletes and
/// truncates, and the console only offers read commands.
#[model(table = "_ledger_entries")]
pub struct LedgerEntry {
    pub id: Uuid,
    pub action: String,
    pub subject: Option<Value>,
    pub object: Option<Value>,
    pub scope: Option<Value>,
    #[default]
    pub data: Value,
    #[default]
    pub context: Value,
    pub idempotency_key: Option<String>,
    pub occurred_at: Timestamp,
    pub created_at: Timestamp,
}

impl LedgerEntry {
    pub fn actor_label(&self) -> String {
        self.subject.as_ref().map_or_else(
            || String::from("system"),
            |subject| {
                text(subject, "email")
                    .or_else(|| text(subject, "label"))
                    .or_else(|| text(subject, "id"))
                    .unwrap_or_else(|| String::from("?"))
            },
        )
    }

    /// The record acted on, as `role:editor`.
    pub fn object_label(&self) -> String {
        let Some(object) = self.object.as_ref() else {
            return String::new();
        };

        let kind = text(object, "type").unwrap_or_default();
        let name = text(object, "label").or_else(|| text(object, "id")).unwrap_or_default();

        format!("{kind}:{name}")
    }

    pub fn source(&self) -> String {
        text(&self.context, "source").unwrap_or_else(|| String::from("?"))
    }

    /// A one-line description of what changed: `name: a -> b` for updates, the key facts otherwise.
    pub fn summary(&self) -> String {
        if let Some(changes) = self.data.get("changes").and_then(Value::as_object) {
            return changes
                .iter()
                .map(|(column, change)| {
                    let (old, new) = (&change["old"], &change["new"]);
                    if old == REDACTED && new == REDACTED {
                        format!("{column}: changed {REDACTED}")
                    } else {
                        format!("{column}: {} -> {}", short(old), short(new))
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
        }

        if let Some(fields) = self
            .data
            .as_object()
            .filter(|fields| !fields.contains_key("attributes"))
        {
            return fields
                .iter()
                .map(|(key, value)| format!("{key}: {}", short(value)))
                .collect::<Vec<_>>()
                .join(", ");
        }

        String::new()
    }
}

fn text(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(text) => Some(text.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn short(value: &Value) -> String {
    let rendered = match value {
        Value::String(text) => text.clone(),
        Value::Null => String::from("null"),
        other => other.to_string(),
    };

    if rendered.chars().count() > 40 {
        format!("{}...", rendered.chars().take(37).collect::<String>())
    } else {
        rendered
    }
}

/// The ways to narrow the ledger. Every field that is set must match.
#[derive(Clone, Debug, Default)]
pub struct LedgerFilter {
    /// Exact actions, or patterns with `*` such as `role.*` and `*.deleted`.
    pub actions: Vec<String>,
    /// A user id, an email, or `system` for entries without a user.
    pub actor: Option<String>,
    /// A role the actor held when the action happened.
    pub actor_role: Option<String>,
    /// The record type, such as `role`.
    pub object_type: Option<String>,
    /// The record id or label, such as `editor`.
    pub object: Option<String>,
    /// Keys the entry's scope must contain, such as `("role_id", "...")`.
    pub scope: Vec<(String, String)>,
    pub source: Option<String>,
    pub since: Option<Timestamp>,
    pub until: Option<Timestamp>,
    pub search: Option<String>,
}

impl LedgerFilter {
    pub fn condition(&self) -> Condition {
        db::all([
            self.actions_condition(),
            self.actor.as_deref().map(actor_condition),
            self.actor_role
                .as_ref()
                .map(|role| contains("subject", "roles", json!([role]))),
            self.object_type
                .as_ref()
                .map(|kind| contains("object", "type", json!(kind))),
            self.object
                .as_ref()
                .map(|object| contains("object", "id", json!(object)) | contains("object", "label", json!(object))),
            self.scope_condition(),
            self.source
                .as_ref()
                .map(|source| col("context->source").eq(source.as_str())),
            self.since.map(|since| LedgerEntry::occurred_at.ge(since)),
            self.until.map(|until| LedgerEntry::occurred_at.le(until)),
            self.search.as_deref().map(search_condition),
        ])
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
            && self.actor.is_none()
            && self.actor_role.is_none()
            && self.object_type.is_none()
            && self.object.is_none()
            && self.scope.is_empty()
            && self.source.is_none()
            && self.since.is_none()
            && self.until.is_none()
            && self.search.is_none()
    }

    fn actions_condition(&self) -> Option<Condition> {
        (!self.actions.is_empty()).then(|| db::any(self.actions.iter().map(|action| action_condition(action))))
    }

    fn scope_condition(&self) -> Option<Condition> {
        (!self.scope.is_empty()).then(|| {
            db::all(
                self.scope
                    .iter()
                    .map(|(key, value)| contains("scope", key, json!(value))),
            )
        })
    }
}

fn action_condition(action: &str) -> Condition {
    if !action.contains('*') {
        return col("action").eq(action);
    }

    col("action").like(like_pattern(action, '*'))
}

fn actor_condition(actor: &str) -> Condition {
    if actor == "system" {
        return col("subject").is_null();
    }

    contains("subject", "id", json!(actor)) | contains("subject", "email", json!(actor.to_lowercase()))
}

/// Containment on the whole column, which the ledger's GIN indexes serve.
fn contains(column: &'static str, key: &str, value: Value) -> Condition {
    col(column).json_contains(DbValue::json(json!({ key: value })))
}

fn search_condition(term: &str) -> Condition {
    let pattern = format!("%{}%", escape_like(term));

    col("action").like(pattern.as_str())
        | col("subject->email").like(pattern.as_str())
        | col("object->label").like(pattern.as_str())
        | db::raw!("data::text ilike {pattern}")
}

/// Turn a glob such as `role.*` into a `like` pattern, escaping the characters `like` treats specially.
fn like_pattern(glob: &str, wildcard: char) -> String {
    glob.split(wildcard).map(escape_like).collect::<Vec<_>>().join("%")
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

#[factory(LedgerEntry)]
pub struct LedgerEntryFactory;

impl LedgerEntryFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<LedgerEntry> {
        create!(LedgerEntry {
            action: "role.created",
            subject: None::<Value>,
            object: Some(json!({ "type": "role", "id": fake.uuid(), "label": fake.word() })),
            scope: None::<Value>,
            data: json!({}),
            context: json!({ "source": "cli" }),
            idempotency_key: None::<String>,
            occurred_at: laravel::now(),
            created_at: laravel::now(),
        })
    }
}
