use std::collections::BTreeMap;
use std::sync::Arc;

use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::actions::fields::AUTH_USERS;
use crate::http::handlers::console::resources::{count_live_records, find_resource_or_404};
use crate::models::{Permission, Resource, Role, User};
use crate::support::api::authorized::{Caller, Grant, record_id};
use crate::support::api::document;
use crate::support::api::query::Param;
use crate::support::api::write::Mode;
use crate::support::api::{ApiError, ApiErrors};
use crate::support::authz::{Action, Claims};
use crate::support::registry::{FieldDef, FieldKind, Registry, ResourceDef};

#[laravel::query]
pub struct RecordsIndexQuery {
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub page: Option<i64>,
    #[serde(default)]
    pub per_page: Option<i64>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct SaveRecordInput {
    #[serde(default)]
    pub attributes: Map<String, Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordFieldMeta {
    name: String,
    field_type: &'static str,
    display_name: Option<String>,
    description: Option<String>,
    required: bool,
    sortable: bool,
    searchable: bool,
    unique: bool,
    default_value: Option<Value>,
    enum_values: Vec<String>,
    relation_resource: Option<String>,
    relation_type: Option<&'static str>,
    section: Option<String>,
    position: Option<i32>,
    writable: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RelationOption {
    id: String,
    label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RoleAccessSummary {
    role_name: String,
    actions: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordRow {
    id: String,
    attributes: Map<String, Value>,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(name): Params<String>,
    Query(query): Query<RecordsIndexQuery>,
) -> laravel::Result<Page> {
    let resource_model = find_resource_or_404(&name).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource_def) = snapshot.resource(&resource_model.name) else {
        return Err(laravel::abort(404));
    };

    let caller = caller_for(&user).await?;
    let capabilities = capabilities_for(&resource_def, &caller);
    let page_num = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(25).clamp(1, 100);
    let offset = (page_num - 1) * per_page;
    let search = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string);
    let sort = query
        .sort
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string);

    let (records, total, read_denied, error_message) = if !capabilities.can_read {
        (Vec::new(), 0_i64, true, None)
    } else if !table_exists(&resource_def.name).await {
        (Vec::new(), 0_i64, false, None)
    } else {
        let mut params = Vec::with_capacity(4);
        params.push((String::from("_limit"), Param::Text(per_page.to_string())));
        params.push((String::from("_offset"), Param::Text(offset.to_string())));

        if let Some(sort_value) = &sort {
            params.push((String::from("_sort"), Param::Text(sort_value.clone())));
        } else {
            params.push((String::from("_sort"), Param::Text(String::from("-updated_at"))));
        }

        if let Some(term) = &search
            && let Some(searchable) = first_searchable_field(&resource_def)
        {
            params.push((format!("{searchable}__contains"), Param::Text(term.clone())));
        }

        match Grant::check(Arc::clone(&resource_def), Action::Read, caller, false)
            .map_err(ApiErrors::from)
            .and_then(|grant| grant.list_params(params))
        {
            Ok(access) => {
                let (statement, list_query) = access.list()?;
                let rows = statement.query()?.select().await?;
                let doc = document::page(&access.resource, &rows, list_query)?;
                let total = doc["meta"]["total"].as_i64().unwrap_or(0);
                let items = parse_record_rows(&doc["data"]);
                (items, total, false, None)
            }
            Err(errors) => (Vec::new(), 0_i64, false, Some(format_api_errors(&errors))),
        }
    };

    let last_page = ((total + per_page - 1) / per_page).max(1);
    let fields = build_field_meta(&resource_def, &[]);
    let record_count = count_live_records(&resource_model.name).await;

    Ok(inertia::render(
        "console/records/Index",
        props! {
            resource => json!({
                "id": resource_model.id,
                "name": resource_model.name,
                "description": resource_model.description,
                "enabled": resource_model.enabled,
                "readOnly": resource_model.read_only,
                "recordCount": record_count,
                "fieldCount": resource_def.fields.len(),
            }),
            fields => fields,
            records => records,
            capabilities => json!({
                "canRead": capabilities.can_read,
                "canCreate": capabilities.can_create,
                "canUpdate": capabilities.can_update,
                "canDelete": capabilities.can_delete,
            }),
            readDenied => read_denied,
            queryError => error_message,
            filters => json!({
                "search": search.unwrap_or_default(),
                "sort": sort.unwrap_or_else(|| String::from("-updated_at")),
            }),
            pagination => json!({
                "page": page_num,
                "perPage": per_page,
                "total": total,
                "lastPage": last_page,
            }),
        },
    ))
}

pub async fn create(Authenticated(user): Authenticated<User>, Params(name): Params<String>) -> laravel::Result<Page> {
    let resource_model = find_resource_or_404(&name).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource_def) = snapshot.resource(&resource_model.name) else {
        return Err(laravel::abort(404));
    };

    let caller = caller_for(&user).await?;
    let capabilities = capabilities_for(&resource_def, &caller);
    let create_grant = resource_def.grant(Action::Create, &caller.role_ids);
    let writable = create_grant.as_ref().map_or(&[][..], |grant| grant.fields.as_slice());

    let fields = build_field_meta(&resource_def, writable);
    let relation_options = load_relation_options(&resource_def).await;
    let role_access = load_role_access(&resource_model).await?;

    let mut defaults = Map::new();
    for field in &resource_def.fields {
        if let Some(default_val) = &field.default_value {
            defaults.insert(field.name.clone(), default_val.clone());
        }
    }

    Ok(inertia::render(
        "console/records/Edit",
        props! {
            mode => "create",
            resource => json!({
                "id": resource_model.id,
                "name": resource_model.name,
                "description": resource_model.description,
                "enabled": resource_model.enabled,
                "readOnly": resource_model.read_only,
            }),
            record => json!({
                "id": Value::Null,
                "attributes": Value::Object(defaults),
            }),
            fields => fields,
            relationOptions => relation_options,
            roleAccess => role_access,
            capabilities => json!({
                "canRead": capabilities.can_read,
                "canCreate": capabilities.can_create,
                "canUpdate": capabilities.can_update,
                "canDelete": capabilities.can_delete,
            }),
        },
    ))
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(name): Params<String>,
    Valid(input): Valid<SaveRecordInput>,
) -> laravel::Result<Redirect> {
    let resource_model = find_resource_or_404(&name).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource_def) = snapshot.resource(&resource_model.name) else {
        return Err(laravel::abort(404));
    };

    let caller = caller_for(&user).await?;
    let body = jsonapi_body(&resource_def, None, input.attributes);

    let access = match Grant::check(Arc::clone(&resource_def), Action::Create, caller, false).map_err(ApiErrors::from) {
        Ok(grant) => match grant.write(Mode::Create, None, Some(&body)).await {
            Ok(access) => access,
            Err(errors) => invalid!(record => format_api_errors(&errors)),
        },
        Err(errors) => invalid!(record => format_api_errors(&errors)),
    };

    let (statement, attributes) = access.insert()?;
    let row = statement.query()?.use_write_connection().select_one().await?;
    let saved = match document::saved_record(&access.resource, attributes, row.as_ref())? {
        Ok(doc) => doc,
        Err(error) => invalid!(record => error.detail),
    };

    let id = saved["data"]["id"].as_str().unwrap_or_default();
    inertia::flash("toast", format!("Created record in `{}`.", resource_model.name))?;

    Ok(Redirect::to(format!(
        "/console/resources/{}/records/{id}",
        resource_model.name
    )))
}

pub async fn edit(
    Authenticated(user): Authenticated<User>,
    Params((name, raw_id)): Params<(String, String)>,
) -> laravel::Result<Page> {
    let resource_model = find_resource_or_404(&name).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource_def) = snapshot.resource(&resource_model.name) else {
        return Err(laravel::abort(404));
    };

    let id = record_id(&resource_def, &raw_id).map_err(|_| laravel::abort(404))?;
    let caller = caller_for(&user).await?;
    let capabilities = capabilities_for(&resource_def, &caller);

    let update_grant = resource_def.grant(Action::Update, &caller.role_ids);
    let writable = update_grant.as_ref().map_or(&[][..], |grant| grant.fields.as_slice());
    let fields = build_field_meta(&resource_def, writable);

    let access = Grant::check(Arc::clone(&resource_def), Action::Read, caller, true)
        .map_err(|_| laravel::abort_with(403, "Your role does not allow viewing this record."))?
        .show(id, None)
        .map_err(|_| laravel::abort(400))?;

    let row = access.show()?.query()?.select_one().await?;
    let found = document::found(&access.resource, row.as_ref())?.ok_or_else(|| laravel::abort(404))?;

    let relation_options = load_relation_options(&resource_def).await;
    let role_access = load_role_access(&resource_model).await?;

    Ok(inertia::render(
        "console/records/Edit",
        props! {
            mode => "edit",
            resource => json!({
                "id": resource_model.id,
                "name": resource_model.name,
                "description": resource_model.description,
                "enabled": resource_model.enabled,
                "readOnly": resource_model.read_only,
            }),
            record => json!({
                "id": found["data"]["id"],
                "attributes": found["data"]["attributes"],
            }),
            fields => fields,
            relationOptions => relation_options,
            roleAccess => role_access,
            capabilities => json!({
                "canRead": capabilities.can_read,
                "canCreate": capabilities.can_create,
                "canUpdate": capabilities.can_update,
                "canDelete": capabilities.can_delete,
            }),
        },
    ))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params((name, raw_id)): Params<(String, String)>,
    Valid(input): Valid<SaveRecordInput>,
) -> laravel::Result<Redirect> {
    let resource_model = find_resource_or_404(&name).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource_def) = snapshot.resource(&resource_model.name) else {
        return Err(laravel::abort(404));
    };

    let id = record_id(&resource_def, &raw_id).map_err(|_| laravel::abort(404))?;
    let caller = caller_for(&user).await?;
    let body = jsonapi_body(&resource_def, Some(id), input.attributes);

    let access = match Grant::check(Arc::clone(&resource_def), Action::Update, caller, true).map_err(ApiErrors::from) {
        Ok(grant) => match grant.write(Mode::Patch, Some(id), Some(&body)).await {
            Ok(access) => access,
            Err(errors) => invalid!(record => format_api_errors(&errors)),
        },
        Err(errors) => invalid!(record => format_api_errors(&errors)),
    };

    let (statement, attributes) = access.update()?;
    let row = statement.query()?.use_write_connection().select_one().await?;
    if let Err(error) = document::saved_record(&access.resource, attributes, row.as_ref())? {
        invalid!(record => error.detail);
    }

    inertia::flash("toast", "Saved record changes.")?;

    Ok(Redirect::to(format!(
        "/console/resources/{}/records/{id}",
        resource_model.name
    )))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params((name, raw_id)): Params<(String, String)>,
) -> laravel::Result<Redirect> {
    let resource_model = find_resource_or_404(&name).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource_def) = snapshot.resource(&resource_model.name) else {
        return Err(laravel::abort(404));
    };

    let id = record_id(&resource_def, &raw_id).map_err(|_| laravel::abort(404))?;
    let caller = caller_for(&user).await?;
    let access = Grant::check(Arc::clone(&resource_def), Action::Delete, caller, true)
        .map_err(|_| laravel::abort_with(403, "Your role does not allow deleting this record."))?
        .delete(id);

    let deleted = access.delete()?.query()?.update_returning().await?;
    if deleted.is_none() {
        return Err(laravel::abort(404));
    }

    inertia::flash("toast", format!("Soft-deleted record `{id}`."))?;

    Ok(Redirect::to(format!(
        "/console/resources/{}/records",
        resource_model.name
    )))
}

struct Capabilities {
    can_read: bool,
    can_create: bool,
    can_update: bool,
    can_delete: bool,
}

fn capabilities_for(resource: &ResourceDef, caller: &Caller) -> Capabilities {
    Capabilities {
        can_read: resource.grant(Action::Read, &caller.role_ids).is_some(),
        can_create: !resource.read_only && resource.grant(Action::Create, &caller.role_ids).is_some(),
        can_update: !resource.read_only && resource.grant(Action::Update, &caller.role_ids).is_some(),
        can_delete: !resource.read_only && resource.grant(Action::Delete, &caller.role_ids).is_some(),
    }
}

async fn caller_for(user: &User) -> laravel::Result<Caller> {
    let mut role_ids = user
        .live_roles()
        .await?
        .into_iter()
        .map(|role| role.id)
        .collect::<Vec<_>>();
    role_ids.sort_unstable();
    role_ids.dedup();

    Ok(Caller {
        role_ids,
        claims: Claims {
            id: Some(user.id.to_string()),
        },
    })
}

fn build_field_meta(resource: &ResourceDef, writable: &[String]) -> Vec<RecordFieldMeta> {
    let mut fields = resource
        .fields
        .iter()
        .map(|field| field_meta(field, writable))
        .collect::<Vec<_>>();
    fields.sort_by(|left, right| {
        (left.position.is_none(), left.position, &left.name).cmp(&(
            right.position.is_none(),
            right.position,
            &right.name,
        ))
    });
    fields
}

fn field_meta(field: &FieldDef, writable: &[String]) -> RecordFieldMeta {
    let enum_values = field.enum_values.clone();
    let relation_resource = field.relation.as_ref().map(|relation| relation.resource.clone());
    let relation_type = field.relation.as_ref().map(|relation| relation.kind.as_str());

    RecordFieldMeta {
        name: field.name.clone(),
        field_type: field_kind_name(field.kind),
        display_name: field.display_name.clone(),
        description: field.description.clone(),
        required: field.required,
        sortable: field.sortable,
        searchable: field.searchable,
        unique: field.unique,
        default_value: field.default_value.clone(),
        enum_values,
        relation_resource,
        relation_type,
        section: field.section.clone(),
        position: field.position,
        writable: writable.iter().any(|name| name == &field.name),
    }
}

const fn field_kind_name(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::String => "string",
        FieldKind::Text => "text",
        FieldKind::Number => "number",
        FieldKind::Boolean => "boolean",
        FieldKind::Datetime => "datetime",
        FieldKind::Timestamp => "timestamp",
        FieldKind::Uuid => "uuid",
        FieldKind::Json => "json",
        FieldKind::Enum => "enum",
        FieldKind::Relation => "relation",
        FieldKind::Other => "string",
    }
}

fn first_searchable_field(resource: &ResourceDef) -> Option<&str> {
    resource
        .fields
        .iter()
        .find(|field| field.searchable)
        .or_else(|| {
            resource
                .fields
                .iter()
                .find(|field| matches!(field.kind, FieldKind::String | FieldKind::Text))
        })
        .map(|field| field.name.as_str())
}

fn parse_record_rows(data: &Value) -> Vec<RecordRow> {
    data.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|item| {
                    let id = item.get("id")?.as_str()?.to_string();
                    let attributes = item.get("attributes")?.as_object()?.clone();
                    Some(RecordRow { id, attributes })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn jsonapi_body(resource: &ResourceDef, id: Option<Uuid>, attributes: Map<String, Value>) -> Vec<u8> {
    let mut data = Map::new();
    data.insert(String::from("type"), json!(resource.name));
    if let Some(id) = id {
        data.insert(String::from("id"), json!(id));
    }
    data.insert(String::from("attributes"), Value::Object(attributes));

    serde_json::to_vec(&json!({ "data": Value::Object(data) })).unwrap_or_default()
}

fn format_api_errors(errors: &ApiErrors) -> String {
    errors
        .errors()
        .iter()
        .map(|error: &ApiError| error.detail.as_str())
        .collect::<Vec<_>>()
        .join("; ")
}

async fn table_exists(table_name: &str) -> bool {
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

async fn load_relation_options(resource: &ResourceDef) -> BTreeMap<String, Vec<RelationOption>> {
    let mut options = BTreeMap::new();

    for field in &resource.fields {
        if field.kind != FieldKind::Relation {
            continue;
        }
        let Some(target) = field.relation.as_ref().map(|relation| relation.resource.as_str()) else {
            continue;
        };

        if options.contains_key(target) {
            continue;
        }

        let candidates = if target == AUTH_USERS {
            match User::query().order_by(User::name).limit(100).get().await {
                Ok(users) => users
                    .into_iter()
                    .map(|user| RelationOption {
                        id: user.id.to_string(),
                        label: format!("{} ({})", user.name, user.email),
                    })
                    .collect(),
                Err(error) => {
                    tracing::warn!(target, %error, "Failed to load user options for relation field");
                    Vec::new()
                }
            }
        } else if table_exists(target).await {
            let safe_table = target.replace('"', "");
            let sql = format!(
                "SELECT id, data FROM \"{safe_table}\" WHERE deleted_at IS NULL ORDER BY updated_at DESC LIMIT 100"
            );
            let rows = match db::default_connection() {
                Ok(connection) => match connection.query(db::AssertSqlSafe(sql)).select().await {
                    Ok(rows) => rows,
                    Err(error) => {
                        tracing::warn!(target, %error, "Failed to query relation target options");
                        Vec::new()
                    }
                },
                Err(error) => {
                    tracing::warn!(target, %error, "Failed to acquire DB connection for relation target options");
                    Vec::new()
                }
            };

            rows.into_iter()
                .filter_map(|row| {
                    let id = row.try_get::<Uuid>("id").ok()?;
                    let id_str = id.to_string();
                    let data = row.try_get::<Value>("data").ok().unwrap_or(Value::Null);
                    let label = data
                        .as_object()
                        .and_then(|map| {
                            ["title", "name", "slug", "email", "label"]
                                .iter()
                                .find_map(|key| map.get(*key).and_then(Value::as_str))
                        })
                        .map_or_else(|| id_str.clone(), |text| format!("{text} ({})", &id_str[..8]));
                    Some(RelationOption { id: id_str, label })
                })
                .collect()
        } else {
            Vec::new()
        };

        options.insert(target.to_string(), candidates);
    }

    options
}

async fn load_role_access(resource: &Resource) -> laravel::Result<Vec<RoleAccessSummary>> {
    let (roles, permissions) = tokio::try_join!(
        Role::all_live(),
        Permission::query()
            .filter(Permission::resource_id.eq(resource.id))
            .get(),
    )?;

    let mut summaries = Vec::with_capacity(roles.len());
    for role in roles {
        let mut actions = permissions
            .iter()
            .filter(|permission| permission.role_id == role.id)
            .map(|permission| permission.action.to_string())
            .collect::<Vec<_>>();
        if !actions.is_empty() {
            actions.sort();
            actions.dedup();
            summaries.push(RoleAccessSummary {
                role_name: role.name,
                actions,
            });
        }
    }

    Ok(summaries)
}
