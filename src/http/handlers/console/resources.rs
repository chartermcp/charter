use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::Value;

use crate::actions::ledger as ledger_action;
use crate::actions::resources::{self, NewResource};
use crate::models::{Field, LedgerFilter, Permission, Resource, Role};
use crate::support::auth_gates;
use crate::support::registry::{self, PUBLIC_ROLE};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceDetail {
    pub id: laravel::str::Uuid,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub read_only: bool,
    pub allow_anonymous_access: bool,
    pub record_count: u64,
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

pub async fn index() -> laravel::Result<Response> {
    let mut live = Resource::all_live().await?;
    live.sort_by(|left, right| left.name.cmp(&right.name));

    if let Some(first) = live.first() {
        return Ok(Redirect::to(format!("/console/resources/{}/records", first.name)).into_response());
    }

    Ok(inertia::render("console/resources/Empty", props! {}).into_response())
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

pub async fn show(Params(name): Params<String>) -> laravel::Result<Page> {
    let resource = find_resource_or_404(&name).await?;
    let detail = resource_detail(&resource).await?;
    let usage_map = field_usage_map().await?;

    let joined = resource.fields().joined().get().await?;
    let mut bound_fields = Vec::with_capacity(joined.len());
    let mut attached_ids = HashSet::with_capacity(joined.len());

    for bound in joined {
        if bound.deleted_at.is_some() {
            continue;
        }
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
            relations: bound.model.relations,
            used_by,
            required: bound.join.required,
            sortable: bound.join.sortable,
            searchable: bound.join.searchable,
            unique: bound.join.unique,
            default_value: bound.join.default_value,
            validations: bound.join.validations,
            generated_from: bound.join.generated_from,
            section: bound.join.section,
            position: bound.join.position,
        });
    }
    bound_fields.sort_by(|left, right| {
        (left.position.is_none(), left.position, &left.name).cmp(&(
            right.position.is_none(),
            right.position,
            &right.name,
        ))
    });

    let mut available_fields = Field::all_live()
        .await?
        .into_iter()
        .filter(|field| !attached_ids.contains(&field.id))
        .map(|field| AvailableField {
            id: field.id,
            name: field.name,
            field_type: field.field_type,
            display_name: field.display_name,
            enum_values: field.enum_values,
        })
        .collect::<Vec<_>>();
    available_fields.sort_by(|left, right| left.name.cmp(&right.name));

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

pub async fn settings(Params(name): Params<String>) -> laravel::Result<Page> {
    let resource = find_resource_or_404(&name).await?;
    let ledger_filter = LedgerFilter {
        scope: vec![(String::from("resource_id"), resource.id.to_string())],
        ..LedgerFilter::default()
    };

    let ((table_exists, record_count), joined_fields, roles, permissions, ledger_page) = tokio::try_join!(
        async { Ok::<_, laravel::Error>(table_status_and_count(&resource.name).await) },
        resource.fields().joined().get(),
        Role::all_live(),
        Permission::query()
            .filter(Permission::resource_id.eq(resource.id))
            .get(),
        ledger_action::list(ledger_filter.condition(), 5, false),
    )?;

    let detail = resource_detail_with_count(&resource, record_count);

    let field_count = joined_fields
        .into_iter()
        .filter(|field| field.deleted_at.is_none())
        .count();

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

    let recent_activity = ledger_page
        .entries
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

pub async fn find_resource_or_404(name: &str) -> laravel::Result<Resource> {
    Resource::query()
        .filter(Resource::deleted_at.is_null() & Resource::name.eq(name))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))
}

pub async fn field_usage_map() -> laravel::Result<HashMap<laravel::str::Uuid, Vec<String>>> {
    let mut usage: HashMap<laravel::str::Uuid, Vec<String>> = HashMap::new();
    let resources = Resource::all_live().await?;

    for resource in resources {
        for field in resource.fields().joined().get().await? {
            if field.deleted_at.is_some() {
                continue;
            }
            usage.entry(field.id).or_default().push(resource.name.clone());
        }
    }

    for list in usage.values_mut() {
        list.sort();
        list.dedup();
    }

    Ok(usage)
}

async fn resource_detail(resource: &Resource) -> laravel::Result<ResourceDetail> {
    let (_, record_count) = table_status_and_count(&resource.name).await;
    Ok(resource_detail_with_count(resource, record_count))
}

fn resource_detail_with_count(resource: &Resource, record_count: u64) -> ResourceDetail {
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

async fn table_status_and_count(table_name: &str) -> (bool, u64) {
    let connection = match db::default_connection() {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!(table = table_name, %error, "Failed to acquire default DB connection");
            return (false, 0);
        }
    };

    let has_table = match connection.schema().has_table(table_name).await {
        Ok(exists) => exists,
        Err(error) => {
            tracing::warn!(table = table_name, %error, "Failed to check whether resource table exists");
            return (false, 0);
        }
    };

    if !has_table {
        return (false, 0);
    }

    let count = match db::table(table_name)
        .filter(db::col("deleted_at").is_null())
        .count()
        .await
    {
        Ok(count) => count,
        Err(error) => {
            tracing::warn!(table = table_name, %error, "Failed to count live records for resource table");
            0
        }
    };

    (true, count)
}

pub async fn count_live_records(table_name: &str) -> u64 {
    table_status_and_count(table_name).await.1
}
