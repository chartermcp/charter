use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::Value;

use crate::actions::ledger as ledger_action;
use crate::actions::resources::{self, NewResource};
use crate::models::{Field, LedgerFilter, Permission, Resource, Role, User};
use crate::support::api::authorized::{Caller, Grant};
use crate::support::auth_gates;
use crate::support::authz::Action;
use crate::support::registry::{self, PUBLIC_ROLE, Registry, ResourceDef};
use crate::support::relation::Relation;

/// Resources counted at once, kept low so one page can't take the whole connection pool.
pub(crate) const COUNT_CONCURRENCY: usize = 4;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceDetail {
    pub id: laravel::str::Uuid,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub read_only: bool,
    pub allow_anonymous_access: bool,
    /// How many live records the signed-in user can read.
    pub record_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingRow {
    pub field_id: laravel::str::Uuid,
    pub name: String,
    pub field_type: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub enum_values: Option<Value>,
    pub relations: Option<Value>,
    pub used_by: Vec<String>,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub unique: bool,
    pub sensitive: bool,
    pub default_value: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub section: Option<String>,
    pub position: Option<i32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableField {
    pub id: laravel::str::Uuid,
    pub name: String,
    pub field_type: String,
    pub display_name: Option<String>,
    pub enum_values: Option<Value>,
    pub sensitive: bool,
}

#[laravel::input]
#[validate(authenticated)]
pub struct StoreResourceInput {
    #[validate(required)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub allow_anonymous_access: bool,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateResourceInput {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub allow_anonymous_access: bool,
}

const fn default_true() -> bool {
    true
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let live = Resource::all_live().await?;

    if live.is_empty() {
        return Ok(inertia::render("console/resources/Empty", props! {}).into_response());
    }

    let registry = laravel::resolve::<Registry>().await?;
    let (snapshot, caller, tables) = tokio::try_join!(registry.snapshot(), Caller::for_user(&user), async {
        Ok(existing_tables().await)
    })?;

    let resources = task::map(live, COUNT_CONCURRENCY, |resource| {
        let grant = snapshot
            .resource(&resource.name)
            .filter(|_| tables.contains(&resource.name))
            .and_then(|definition| read_grant(definition, caller.clone()));
        async move {
            let record_count = match grant {
                Some(grant) => count_granted(&grant).await?,
                None => 0,
            };
            Ok::<_, laravel::Error>(detail_with_count(&resource, record_count))
        }
    })
    .await?;

    Ok(inertia::render("console/resources/Index", props! { resources }).into_response())
}

pub async fn store(Valid(input): Valid<StoreResourceInput>) -> laravel::Result<Redirect> {
    let created = match resources::create(NewResource {
        name: input.name,
        enabled: input.enabled,
        description: input.description.map(|value| value.trim().to_string()),
        read_only: input.read_only,
        allow_anonymous_access: input.allow_anonymous_access,
    })
    .await
    {
        Ok(resource) => resource,
        Err(error) => invalid!(name => error.to_string()),
    };

    inertia::flash("toast", format!("Created resource `{}`.", created.name))?;

    Ok(Redirect::to(format!("/console/resources/{}", created.name)))
}

pub async fn show(Authenticated(user): Authenticated<User>, Params(name): Params<String>) -> laravel::Result<Page> {
    let resource = find_resource_or_404(&name).await?;
    let detail = resource_detail(&resource, &user).await?;
    let usage_map = field_usage_map().await?;

    let joined = resource.bound_fields().await?;
    let mut bound_fields = Vec::with_capacity(joined.len());
    let mut attached_ids = HashSet::with_capacity(joined.len());

    for bound in joined {
        attached_ids.insert(bound.id);
        let used_by = usage_map.get(&bound.id).cloned().unwrap_or_default();
        bound_fields.push(BindingRow {
            field_id: bound.id,
            name: bound.model.name,
            field_type: bound.model.field_type,
            display_name: bound.model.display_name,
            description: bound.model.description,
            content_type: bound.model.content_type,
            enum_values: bound.model.enum_values,
            relations: bound.model.relations.map(Relation::normalize),
            used_by,
            required: bound.join.required,
            sortable: bound.join.sortable,
            searchable: bound.join.searchable,
            unique: bound.join.unique,
            sensitive: bound.model.sensitive,
            default_value: bound.join.default_value,
            validations: bound.join.validations,
            generated_from: bound.join.generated_from,
            section: bound.join.section,
            position: bound.join.position,
        });
    }

    let available_fields = Field::all_live()
        .await?
        .into_iter()
        .filter(|field| !attached_ids.contains(&field.id))
        .map(|field| AvailableField {
            id: field.id,
            name: field.name,
            field_type: field.field_type,
            display_name: field.display_name,
            enum_values: field.enum_values,
            sensitive: field.sensitive,
        })
        .collect::<Vec<_>>();

    Ok(inertia::render(
        "console/resources/Show",
        props! {
            resource => detail,
            bindings => bound_fields,
            availableFields => available_fields,
        },
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RoleAccessRow {
    role_name: String,
    actions: Vec<&'static str>,
    is_anonymous: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResourceActivityRow {
    id: laravel::str::Uuid,
    action: String,
    actor: String,
    source: String,
    summary: String,
    occurred_at: String,
}

pub async fn settings(Authenticated(user): Authenticated<User>, Params(name): Params<String>) -> laravel::Result<Page> {
    let resource = find_resource_or_404(&name).await?;
    let ledger_filter = LedgerFilter {
        scope: vec![(String::from("resource_id"), resource.id.to_string())],
        ..LedgerFilter::default()
    };

    let (table_exists, detail, joined_fields, roles, permissions, ledger_entries) = tokio::try_join!(
        async { Ok(table_exists(&resource.name).await) },
        resource_detail(&resource, &user),
        resource.bound_fields(),
        Role::all_live(),
        Permission::query()
            .filter(Permission::resource_id.eq(resource.id))
            .get(),
        ledger_action::recent(ledger_filter.condition(), 5),
    )?;

    let field_count = joined_fields.len();

    let mut role_access = Vec::with_capacity(roles.len());
    for role in roles {
        let mut actions = permissions
            .iter()
            .filter(|permission| permission.role_id == role.id)
            .map(|permission| permission.action.as_str())
            .collect::<Vec<_>>();
        if !actions.is_empty() {
            actions.sort_unstable();
            actions.dedup();
            role_access.push(RoleAccessRow {
                is_anonymous: role.name == PUBLIC_ROLE,
                role_name: role.name,
                actions,
            });
        }
    }

    let recent_activity = ledger_entries
        .into_iter()
        .map(|entry| ResourceActivityRow {
            id: entry.id,
            actor: entry.actor_label(),
            source: entry.source(),
            summary: entry.summary(),
            action: entry.action,
            occurred_at: entry.occurred_at.to_string(),
        })
        .collect::<Vec<_>>();

    let docs_enabled = !auth_gates::charter().disable_docs;

    Ok(inertia::render(
        "console/resources/Settings",
        props! {
            resource => detail,
            fieldCount => field_count,
            tableExists => table_exists,
            roleAccess => role_access,
            recentActivity => recent_activity,
            docsEnabled => docs_enabled,
        },
    ))
}

pub async fn update(
    Params(name): Params<String>,
    Valid(input): Valid<UpdateResourceInput>,
) -> laravel::Result<Redirect> {
    let mut resource = find_resource_or_404(&name).await?;

    let description = match resources::optional_description(input.description.map(|value| value.trim().to_string())) {
        Ok(value) => value,
        Err(error) => invalid!(description => error.to_string()),
    };

    if resource.enabled != input.enabled {
        resources::set_enabled(resource.id, input.enabled).await?;
        resource = Resource::find_live_or_fail(resource.id).await?;
    }

    update!(resource {
        description: description,
        read_only: input.read_only,
        allow_anonymous_access: input.allow_anonymous_access,
    })
    .await?;

    registry::invalidate().await?;
    inertia::flash("toast", format!("Saved settings for `{}`.", resource.name))?;

    Ok(Redirect::to(format!("/console/resources/{}/settings", resource.name)))
}

pub async fn destroy(Params(name): Params<String>) -> laravel::Result<Redirect> {
    let resource = find_resource_or_404(&name).await?;
    resources::delete(resource.id).await?;
    inertia::flash("toast", format!("Soft-deleted resource `{}`.", resource.name))?;

    Ok(Redirect::to("/console"))
}

pub(crate) async fn find_resource_or_404(name: &str) -> laravel::Result<Resource> {
    Resource::query()
        .filter(Resource::deleted_at.is_null() & Resource::name.eq(name))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))
}

pub(crate) async fn field_usage_map() -> laravel::Result<HashMap<laravel::str::Uuid, Vec<String>>> {
    let mut usage: HashMap<laravel::str::Uuid, Vec<String>> = HashMap::new();
    let mut resources = Resource::all_live().await?;
    resources
        .load_where(Resource::fields, Field::deleted_at.is_null())
        .await?;

    for resource in resources {
        for field in &resource.fields {
            usage.entry(field.id).or_default().push(resource.name.clone());
        }
    }

    Ok(usage)
}

async fn resource_detail(resource: &Resource, user: &User) -> laravel::Result<ResourceDetail> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let record_count = match snapshot.resource(&resource.name) {
        Some(resource) => readable_record_count(&resource, Caller::for_user(user).await?).await?,
        None => 0,
    };

    Ok(detail_with_count(resource, record_count))
}

fn detail_with_count(resource: &Resource, record_count: i64) -> ResourceDetail {
    ResourceDetail {
        id: resource.id,
        name: resource.name.clone(),
        description: resource.description.clone(),
        enabled: resource.enabled,
        read_only: resource.read_only,
        allow_anonymous_access: resource.allow_anonymous_access,
        record_count,
        created_at: resource.created_at.to_string(),
        updated_at: resource.updated_at.to_string(),
    }
}

/// How many live records `caller` can read: none without a read grant.
pub(crate) async fn readable_record_count(resource: &Arc<ResourceDef>, caller: Caller) -> laravel::Result<i64> {
    let Some(grant) = read_grant(Arc::clone(resource), caller) else {
        return Ok(0);
    };

    if !table_exists(&resource.name).await {
        return Ok(0);
    }

    count_granted(&grant).await
}

fn read_grant(resource: Arc<ResourceDef>, caller: Caller) -> Option<Grant> {
    // INTENTIONAL: a missing read grant means the caller can read no records of this resource.
    Grant::check(resource, Action::Read, caller, false).ok()
}

async fn count_granted(grant: &Grant) -> laravel::Result<i64> {
    let row = grant.count().query()?.select_one().await?;

    Ok(row.map(|row| row.try_get::<i64>("total")).transpose()?.unwrap_or(0))
}

/// Names of every table on the default connection. Empty when the lookup fails, matching the
/// `false` that [`table_exists`] falls back to.
pub(crate) async fn existing_tables() -> HashSet<String> {
    let tables = async { db::default_connection()?.schema().tables().await };

    match tables.await {
        Ok(tables) => tables.into_iter().map(|table| table.name).collect(),
        Err(error) => {
            tracing::warn!(%error, "Failed to list resource tables");
            HashSet::new()
        }
    }
}

pub(crate) async fn table_exists(table_name: &str) -> bool {
    let connection = match db::default_connection() {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!(table = table_name, %error, "Failed to acquire default DB connection");
            return false;
        }
    };

    match connection.schema().has_table(table_name).await {
        Ok(exists) => exists,
        Err(error) => {
            tracing::warn!(table = table_name, %error, "Failed to check resource table existence");
            false
        }
    }
}
