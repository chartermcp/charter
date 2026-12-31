//! Reading the ledger: filtering, lookup by id prefix, record history and activity summaries.

use std::collections::BTreeMap;

use laravel::db::{self, AssertSqlSafe, Condition, col};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::{Value, json};
use thiserror::Error;

use crate::models::{LedgerEntry, LedgerFilter, Resource, Role, User};
use crate::support::names;

/// Lookup and parse failures from ledger queries. Display text stays stable for CLI and MCP.
#[derive(Debug, Error)]
pub enum LedgerError {
    #[error("`{raw}` is not a time: use 30m, 2h, 7d, 2w, a date or a timestamp")]
    InvalidTime { raw: String },
    #[error("`{prefix}` is not a ledger entry id")]
    InvalidEntryId { prefix: String },
    #[error("no ledger entry starts with `{prefix}`")]
    EntryNotFound { prefix: String },
    #[error("more than one ledger entry starts with `{prefix}`: use more characters")]
    EntryAmbiguous { prefix: String },
    #[error("no ledger entries found for `{raw}`")]
    RecordNotFound { raw: String },
    #[error("`{raw}` matches more than one record: {candidates}")]
    RecordAmbiguous { raw: String, candidates: String },
    #[error("no role named `{name}`")]
    RoleNotFound { name: String },
    #[error("no resource named `{name}`")]
    ResourceNotFound { name: String },
    #[error("no user with email `{user}`")]
    UserNotFound { user: String },
}

const ACTOR: &str = "coalesce(subject->>'email', 'system')";
const DAY: &str = "to_char(occurred_at, 'YYYY-MM-DD')";

/// Narrowing options as a user writes them, before names are resolved to ids.
#[derive(Clone, Debug, Default)]
pub struct Filters {
    pub action: Vec<String>,
    pub actor: Option<String>,
    pub actor_role: Option<String>,
    pub user: Option<String>,
    pub object: Option<String>,
    pub role: Option<String>,
    pub resource: Option<String>,
    pub source: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub search: Option<String>,
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        self.action.is_empty()
            && self.actor.is_none()
            && self.actor_role.is_none()
            && self.user.is_none()
            && self.object.is_none()
            && self.role.is_none()
            && self.resource.is_none()
            && self.source.is_none()
            && self.since.is_none()
            && self.until.is_none()
            && self.search.is_none()
    }

    pub async fn resolve(&self) -> laravel::Result<LedgerFilter> {
        let (object_type, object) = match self
            .object
            .as_deref()
            .map(|raw| raw.split_once(':').unwrap_or((raw, "")))
        {
            Some((kind, "")) => (Some(kind.to_lowercase()), None),
            Some((kind, name)) => (Some(kind.to_lowercase()), Some(name.to_string())),
            None => (None, None),
        };

        let mut scope = Vec::new();

        if let Some(role) = &self.role {
            scope.push((String::from("role_id"), role_id(role).await?));
        }

        if let Some(resource) = &self.resource {
            scope.push((String::from("resource_id"), resource_id(resource).await?));
        }

        if let Some(user) = &self.user {
            scope.push((String::from("user_id"), user_id(user).await?));
        }

        Ok(LedgerFilter {
            actions: self.action.clone(),
            actor: self.actor.clone(),
            actor_role: self.actor_role.clone(),
            object_type,
            object,
            scope,
            source: self.source.clone(),
            since: self.since.as_deref().map(|raw| parse_when(raw, false)).transpose()?,
            until: self.until.as_deref().map(|raw| parse_when(raw, true)).transpose()?,
            search: self.search.clone().filter(|search| !search.trim().is_empty()),
        })
    }
}

/// How many entries match, and up to `limit` of them.
pub struct Page {
    pub total: u64,
    pub entries: Vec<LedgerEntry>,
}

pub async fn list(condition: Condition, limit: u64, oldest: bool) -> laravel::Result<Page> {
    let total = LedgerEntry::query().filter(condition.clone()).count().await?;
    let entries = ordered(condition, limit, oldest).await?;

    Ok(Page { total, entries })
}

/// Up to `limit` of the newest matching entries, without counting them all.
pub async fn recent(condition: Condition, limit: u64) -> laravel::Result<Vec<LedgerEntry>> {
    ordered(condition, limit, false).await
}

async fn ordered(condition: Condition, limit: u64, oldest: bool) -> laravel::Result<Vec<LedgerEntry>> {
    let order = if oldest {
        LedgerEntry::occurred_at.asc()
    } else {
        LedgerEntry::occurred_at.desc()
    };

    LedgerEntry::query()
        .filter(condition)
        .order_by(order)
        .order_by(LedgerEntry::id.desc())
        .limit(limit)
        .get()
        .await
}

/// Read `30m`, `2h`, `7d`, `2w`, a date (`2026-12-01`) or a timestamp. A bare date means the start of
/// that day, or the end of it when `end_of_day` is set.
pub fn parse_when(raw: &str, end_of_day: bool) -> laravel::Result<Timestamp> {
    let raw = raw.trim();
    let invalid = || LedgerError::InvalidTime { raw: raw.to_string() };

    if let Some((amount, unit)) = raw.split_at_checked(raw.len().saturating_sub(1))
        && let Ok(amount) = amount.parse::<i64>()
    {
        let now = laravel::now().timestamp();

        return match unit {
            "m" => Ok(now.minus(amount.minutes())),
            "h" => Ok(now.minus(amount.hours())),
            "d" => Ok(now.minus(amount.days())),
            "w" => Ok(now.minus(amount.weeks())),
            _ => Err(invalid().into()),
        };
    }

    if raw.len() == 10 {
        let start: Timestamp = format!("{raw}T00:00:00Z").parse().map_err(|_| invalid())?;

        return Ok(if end_of_day { start.plus(1.days()) } else { start });
    }

    raw.parse().map_err(|_| invalid().into())
}

pub async fn find_by_prefix(prefix: &str) -> laravel::Result<LedgerEntry> {
    let prefix = prefix.trim().to_lowercase();

    if prefix.is_empty() || !prefix.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(LedgerError::InvalidEntryId { prefix }.into());
    }

    let pattern = format!("{prefix}%");
    let mut matches = LedgerEntry::query()
        .filter(db::raw!("id::text like {pattern}"))
        .limit(2)
        .get()
        .await?;

    match matches.len() {
        0 => Err(LedgerError::EntryNotFound { prefix }.into()),
        1 => Ok(matches.remove(0)),
        _ => Err(LedgerError::EntryAmbiguous { prefix }.into()),
    }
}

/// A record the ledger has entries about.
pub struct Record {
    pub kind: String,
    pub id: String,
    pub label: String,
}

/// Find the one record `raw` means, as `role:editor`, `user:ada@example.com` or an id.
pub async fn resolve_record(raw: &str) -> laravel::Result<Record> {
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
        (None, _) => Err(LedgerError::RecordNotFound { raw: raw.to_string() }.into()),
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

            Err(LedgerError::RecordAmbiguous {
                raw: raw.to_string(),
                candidates,
            }
            .into())
        }
    }
}

/// Everything that happened to `record`, oldest first.
pub async fn history(record: &Record, limit: u64) -> laravel::Result<Vec<LedgerEntry>> {
    let filter = LedgerFilter {
        scope: vec![(format!("{}_id", record.kind), record.id.clone())],
        ..LedgerFilter::default()
    };

    let mut entries = recent(filter.condition(), limit).await?;
    entries.reverse();

    Ok(entries)
}

pub struct Summary {
    pub total: u64,
    pub since: Timestamp,
    pub actions: Vec<(String, i64)>,
    pub actors: Vec<(String, i64)>,
    pub days: Vec<(String, i64)>,
}

impl Summary {
    pub fn to_json(&self) -> Value {
        let counts = |counts: &[(String, i64)]| {
            counts
                .iter()
                .map(|(label, entries)| json!({ "label": label, "entries": entries }))
                .collect::<Vec<_>>()
        };

        json!({
            "total": self.total,
            "since": self.since,
            "actions": counts(&self.actions),
            "actors": counts(&self.actors),
            "days": counts(&self.days),
        })
    }
}

pub async fn summary(since: &str) -> laravel::Result<Summary> {
    let since = parse_when(since, false)?;

    let total = LedgerEntry::query()
        .filter(LedgerEntry::occurred_at.ge(since))
        .count()
        .await?;

    if total == 0 {
        return Ok(Summary {
            total,
            since,
            actions: Vec::new(),
            actors: Vec::new(),
            days: Vec::new(),
        });
    }

    Ok(Summary {
        total,
        since,
        actions: counts("action", since, false, 10).await?,
        actors: counts(ACTOR, since, false, 10).await?,
        days: counts(DAY, since, true, 31).await?,
    })
}

async fn counts(
    expression: &'static str,
    since: Timestamp,
    by_label: bool,
    limit: u64,
) -> laravel::Result<Vec<(String, i64)>> {
    let query = db::table("_ledger_entries")
        .filter(col("occurred_at").ge(since))
        .select((
            db::raw!(AssertSqlSafe(expression)).alias("label"),
            col("*").count().alias("total"),
        ))
        .group_by([db::raw!(AssertSqlSafe(expression))]);

    let query = if by_label {
        query.order_by(db::raw!(AssertSqlSafe(expression)))
    } else {
        query.order_by(db::raw!("count(*)").desc())
    };

    query.limit(limit).get::<(String, i64)>().await
}

async fn role_id(name: &str) -> laravel::Result<String> {
    if let Ok(id) = name.parse::<Uuid>() {
        return Ok(id.to_string());
    }

    let role = Role::query()
        .filter(Role::name.eq(names::normalize_identifier(name)))
        .order_by(Role::created_at.desc())
        .first()
        .await?;

    role.map(|role| role.id.to_string())
        .ok_or_else(|| LedgerError::RoleNotFound { name: name.to_string() }.into())
}

async fn resource_id(name: &str) -> laravel::Result<String> {
    if let Ok(id) = name.parse::<Uuid>() {
        return Ok(id.to_string());
    }

    let resource = Resource::query()
        .filter(Resource::name.eq(names::normalize_identifier(name)))
        .order_by(Resource::created_at.desc())
        .first()
        .await?;

    resource
        .map(|resource| resource.id.to_string())
        .ok_or_else(|| LedgerError::ResourceNotFound { name: name.to_string() }.into())
}

async fn user_id(user: &str) -> laravel::Result<String> {
    let user = user.trim();

    if user.parse::<Uuid>().is_ok() {
        return Ok(user.to_string());
    }

    let found = User::query()
        .filter(User::email.eq(user.to_lowercase()))
        .first()
        .await?;

    found
        .map(|user| user.id.to_string())
        .ok_or_else(|| LedgerError::UserNotFound { user: user.to_string() }.into())
}
