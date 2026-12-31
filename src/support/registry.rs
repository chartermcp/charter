//! An in-memory snapshot of resources, their fields and role permissions.
//!
//! Every API request needs these to authorize and plan a query, and none of them change often.
//! Holding them here keeps a request down to its token lookup and one resource statement. Edits made
//! in this process drop the snapshot at once; edits made elsewhere show up when it expires
//! (`CHARTER_REGISTRY_TTL`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use laravel::db;
use laravel::event::{Dispatcher, Event};
use laravel::model::{Created, Deleted, Model, Updated};
use laravel::str::Uuid;
use serde_json::{Map, Value};

use crate::config::charter::Charter;
use crate::models::{Field, Permission, Resource, Role};
use crate::support::authz::{self, Action, ParsedPermission, ResolvedPermission};
use crate::support::relation::{Relation, RelationKind};

pub const PUBLIC_ROLE: &str = "public";

/// Merged permissions by action, then by the sorted role ids that hold them.
type Grants = HashMap<Action, HashMap<Box<[Uuid]>, Option<Arc<ResolvedPermission>>>>;

#[derive(Debug)]
pub struct ResourceDef {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub read_only: bool,
    pub allow_anonymous_access: bool,
    pub fields: Vec<Arc<FieldDef>>,
    permissions: HashMap<Action, Vec<ParsedPermission>>,
    /// Merged permissions per action and role set, filled as callers arrive. They live as long as
    /// the snapshot, so any change to permissions or roles drops them with it.
    grants: RwLock<Grants>,
}

impl ResourceDef {
    pub fn field(&self, name: &str) -> Option<&Arc<FieldDef>> {
        self.fields.iter().find(|field| field.name == name)
    }

    /// What the roles `role_ids` (sorted, without duplicates) may do with `action`, merged once
    /// per role set and shared afterwards. `None` when no role holds the action.
    pub fn grant(&self, action: Action, role_ids: &[Uuid]) -> Option<Arc<ResolvedPermission>> {
        let cached = self
            .grants
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&action)
            .and_then(|by_roles| by_roles.get(role_ids))
            .cloned();

        if let Some(grant) = cached {
            return grant;
        }

        let permissions = self.permissions_for(action, role_ids);
        let grant = (!permissions.is_empty()).then(|| {
            let mut resolved = authz::merge(&permissions);

            if authz::grants_all_fields(&resolved.fields) {
                resolved.fields = self.fields.iter().map(|field| field.name.clone()).collect();
            }

            Arc::new(resolved)
        });

        self.grants
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(action)
            .or_default()
            .insert(role_ids.into(), grant.clone());

        grant
    }

    fn permissions_for(&self, action: Action, role_ids: &[Uuid]) -> Vec<&ParsedPermission> {
        self.permissions
            .get(&action)
            .map(|permissions| {
                permissions
                    .iter()
                    .filter(|permission| role_ids.contains(&permission.role_id))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// What a field stores, parsed once from the field's `field_type` name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    String,
    Text,
    Number,
    Boolean,
    Datetime,
    Timestamp,
    Uuid,
    Json,
    Enum,
    Relation,
    /// A type name this build does not know; values are stored as sent.
    Other,
}

impl FieldKind {
    fn parse(raw: &str) -> Self {
        match raw {
            "string" => Self::String,
            "text" => Self::Text,
            "number" => Self::Number,
            "boolean" => Self::Boolean,
            "datetime" => Self::Datetime,
            "timestamp" => Self::Timestamp,
            "uuid" => Self::Uuid,
            "json" => Self::Json,
            "enum" => Self::Enum,
            "relation" => Self::Relation,
            _ => Self::Other,
        }
    }

    pub fn is_text(self) -> bool {
        matches!(self, Self::String | Self::Text | Self::Enum)
    }

    /// Whether values compare as numbers.
    pub fn is_numeric(self) -> bool {
        matches!(self, Self::Number | Self::Timestamp)
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Text => "text",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Datetime => "datetime",
            Self::Timestamp => "timestamp",
            Self::Uuid => "uuid",
            Self::Json => "json",
            Self::Enum => "enum",
            Self::Relation => "relation",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FieldDef {
    pub name: String,
    pub kind: FieldKind,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub enum_values: Vec<String>,
    pub relation: Option<Relation>,
    pub to_many: bool,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub unique: bool,
    pub sensitive: bool,
    pub default_value: Option<Value>,
    pub validations: Map<String, Value>,
    pub section: Option<String>,
    pub position: Option<i32>,
}

#[derive(Debug, Default)]
pub struct Snapshot {
    resources: HashMap<String, Arc<ResourceDef>>,
    public_role: Option<Uuid>,
}

impl Snapshot {
    pub fn resource(&self, name: &str) -> Option<Arc<ResourceDef>> {
        self.resources.get(name).cloned()
    }

    /// The resource named `name`, unless it is disabled.
    pub fn enabled_resource(&self, name: &str) -> Option<Arc<ResourceDef>> {
        self.resources.get(name).filter(|resource| resource.enabled).cloned()
    }

    pub fn public_role(&self) -> Option<Uuid> {
        self.public_role
    }

    /// Every resource in the snapshot, including ones that are disabled.
    pub(crate) fn resources(&self) -> impl Iterator<Item = &Arc<ResourceDef>> {
        self.resources.values()
    }
}

struct Loaded {
    at: Instant,
    snapshot: Arc<Snapshot>,
}

/// Registered as a singleton so every application, including each test, owns its snapshot.
#[derive(Default)]
pub struct Registry {
    loaded: RwLock<Option<Loaded>>,
}

impl Registry {
    pub async fn snapshot(&self) -> laravel::Result<Arc<Snapshot>> {
        let ttl = Duration::from_secs(u64::try_from(laravel::config().section::<Charter>().registry_ttl).unwrap_or(0));

        if let Some(loaded) = self.loaded.read().unwrap_or_else(PoisonError::into_inner).as_ref()
            && loaded.at.elapsed() < ttl
        {
            return Ok(Arc::clone(&loaded.snapshot));
        }

        let snapshot = Arc::new(load().await?);

        // A snapshot read inside a transaction may hold rows that roll back...
        if !db::in_transaction()? {
            *self.loaded.write().unwrap_or_else(PoisonError::into_inner) = Some(Loaded {
                at: Instant::now(),
                snapshot: Arc::clone(&snapshot),
            });
        }

        Ok(snapshot)
    }

    pub fn forget(&self) {
        *self.loaded.write().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Drop this process's snapshot so the next request reloads it. Inside a transaction it is
/// dropped again after the commit.
pub async fn invalidate() -> laravel::Result<()> {
    let deferred = db::in_transaction()?;
    if deferred {
        // Readers inside the same transaction, such as seeders, must see its writes...
        laravel::resolve::<Registry>().await?.forget();
    }

    db::after_commit(async move || {
        laravel::resolve::<Registry>().await?.forget();
        match crate::support::docs_cache::bump().await {
            // A failed after-commit callback would cancel the ones queued behind it...
            Err(error) if deferred => {
                tracing::error!(%error, "could not invalidate cached docs");
                Ok(())
            }
            result => result,
        }
    })
    .await
}

/// Drop the snapshot whenever a model it is built from changes.
pub fn register(events: &mut Dispatcher) {
    register_model::<Resource>(events);
    register_model::<Field>(events);
    register_model::<Permission>(events);
    register_model::<Role>(events);
}

fn register_model<M: Model>(events: &mut Dispatcher) {
    events.listen_at_dispatch(created::<M>);
    events.listen_at_dispatch(updated::<M>);
    events.listen_at_dispatch(deleted::<M>);
}

async fn created<M: Model>(_: Event<Created<M>>) -> laravel::Result<()> {
    invalidate().await
}

async fn updated<M: Model>(_: Event<Updated<M>>) -> laravel::Result<()> {
    invalidate().await
}

async fn deleted<M: Model>(_: Event<Deleted<M>>) -> laravel::Result<()> {
    invalidate().await
}

#[derive(db::FromRow)]
struct BoundFieldRow {
    resource_id: Uuid,
    name: String,
    field_type: String,
    display_name: Option<String>,
    description: Option<String>,
    #[db(json)]
    enum_values: Option<Value>,
    #[db(json)]
    relations: Option<Value>,
    required: bool,
    sortable: bool,
    searchable: bool,
    unique: bool,
    sensitive: bool,
    #[db(json)]
    default_value: Option<Value>,
    #[db(json)]
    validations: Option<Value>,
    section: Option<String>,
    position: Option<i32>,
}

impl BoundFieldRow {
    fn into_def(self) -> (Uuid, Arc<FieldDef>) {
        let enum_values = self
            .enum_values
            .as_ref()
            .and_then(Value::as_array)
            .map(|values| values.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();

        let relation = self.relations.as_ref().and_then(Relation::from_stored);
        let to_many = self
            .relations
            .as_ref()
            .and_then(RelationKind::from_stored)
            .is_some_and(RelationKind::is_to_many);

        let field = FieldDef {
            name: self.name,
            kind: FieldKind::parse(&self.field_type),
            display_name: self.display_name.filter(|name| !name.is_empty()),
            description: self.description.filter(|description| !description.is_empty()),
            enum_values,
            relation,
            to_many,
            required: self.required,
            sortable: self.sortable,
            searchable: self.searchable,
            unique: self.unique,
            sensitive: self.sensitive,
            default_value: self.default_value.filter(|value| !value.is_null()),
            validations: match self.validations {
                Some(Value::Object(rules)) => rules,
                _ => Map::new(),
            },
            section: self.section.filter(|section| !section.is_empty()),
            position: self.position,
        };

        (self.resource_id, Arc::new(field))
    }
}

async fn load() -> laravel::Result<Snapshot> {
    let (resources, roles, rows, permission_rows) = tokio::try_join!(
        Resource::all_live(),
        Role::all_live(),
        db::query!(
            "SELECT rf.resource_id, f.name, f.field_type, f.display_name, f.description, \
             f.enum_values, f.relations, \
             rf.required, rf.sortable, rf.searchable, rf.\"unique\", f.sensitive, rf.default_value, rf.validations, \
             rf.section, rf.position \
             FROM _resource_field rf JOIN _fields f ON f.id = rf.field_id \
             WHERE f.deleted_at IS NULL ORDER BY rf.position ASC NULLS LAST, f.name ASC"
        )
        .select_as::<BoundFieldRow>(),
        Permission::query().get(),
    )?;

    let mut fields: HashMap<Uuid, Vec<Arc<FieldDef>>> = HashMap::new();

    for (resource_id, field) in rows.into_iter().map(BoundFieldRow::into_def) {
        fields.entry(resource_id).or_default().push(field);
    }

    let live_roles = roles.iter().map(|role| role.id).collect::<HashSet<_>>();
    let mut permissions: HashMap<Uuid, HashMap<Action, Vec<ParsedPermission>>> = HashMap::new();

    for permission in permission_rows {
        if !live_roles.contains(&permission.role_id) {
            continue;
        }

        match ParsedPermission::parse(&permission) {
            Ok(parsed) => permissions
                .entry(permission.resource_id)
                .or_default()
                .entry(permission.action)
                .or_default()
                .push(parsed),
            Err(error) => {
                tracing::warn!(permission = %permission.id, %error, "ignoring unusable permission");
            }
        }
    }

    let resources = resources
        .into_iter()
        .map(|resource| {
            let def = ResourceDef {
                id: resource.id,
                name: resource.name.clone(),
                description: resource.description.filter(|description| !description.is_empty()),
                enabled: resource.enabled,
                read_only: resource.read_only,
                allow_anonymous_access: resource.allow_anonymous_access,
                fields: fields.remove(&resource.id).unwrap_or_default(),
                permissions: permissions.remove(&resource.id).unwrap_or_default(),
                grants: RwLock::default(),
            };

            (resource.name, Arc::new(def))
        })
        .collect();

    Ok(Snapshot {
        resources,
        public_role: roles.iter().find(|role| role.name == PUBLIC_ROLE).map(|role| role.id),
    })
}
