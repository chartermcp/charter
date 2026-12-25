use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::actions::fields::AUTH_USERS;
use crate::http::handlers::console::resources::{find_resource_or_404, readable_record_count, table_exists};
use crate::models::{Permission, Resource, Role, User};
use crate::support::api::authorized::{Caller, Grant, Plan, record_id};
use crate::support::api::document;
use crate::support::api::query::{self, MAX_OFFSET, Param};
use crate::support::api::sql;
use crate::support::api::write::{Mode, WriteFailure};
use crate::support::api::{ApiError, ApiErrors};
use crate::support::authz::{Action, Claims};
use crate::support::ledger::{self, Entry, RecordChange};
use crate::support::registry::{FieldDef, FieldKind, Registry, ResourceDef, Snapshot};
use crate::support::sensitive;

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
    #[serde(default)]
    pub reveal: Option<String>,
    #[serde(default)]
    pub reveal_sensitive: Option<String>,
}

#[laravel::query]
pub struct RecordRevealQuery {
    #[serde(default)]
    pub reveal: Option<String>,
    #[serde(default)]
    pub reveal_sensitive: Option<String>,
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
    sensitive: bool,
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
pub(crate) struct RelationOption {
    pub(crate) id: String,
    pub(crate) label: String,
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
    let record_count = readable_record_count(&resource_def, caller.clone()).await?;
    let requested_page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(25).clamp(1, 100);
    let max_page = MAX_OFFSET / per_page + 1;
    let mut page_num = requested_page.min(max_page);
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
    let reveal = is_reveal_requested(query.reveal.as_deref(), query.reveal_sensitive.as_deref());

    let (records, total, read_denied, error_message) = if !capabilities.can_read {
        (Vec::new(), 0_i64, true, None)
    } else if !table_exists(&resource_def.name).await {
        (Vec::new(), 0_i64, false, None)
    } else {
        match list_records(
            &resource_def,
            caller.clone(),
            page_num,
            per_page,
            sort.as_deref(),
            search.as_deref(),
            reveal,
        )
        .await?
        {
            Ok(doc) => {
                let total = doc["meta"]["total"].as_i64().unwrap_or(0);
                let last_page = last_page_for(total, per_page).min(max_page);
                if page_num > last_page {
                    page_num = last_page;
                    match list_records(
                        &resource_def,
                        caller,
                        page_num,
                        per_page,
                        sort.as_deref(),
                        search.as_deref(),
                        reveal,
                    )
                    .await?
                    {
                        Ok(doc) => (parse_record_rows(&doc["data"]), total, false, None),
                        Err(errors) => (Vec::new(), 0_i64, false, Some(format_api_errors(&errors))),
                    }
                } else {
                    (parse_record_rows(&doc["data"]), total, false, None)
                }
            }
            Err(errors) => (Vec::new(), 0_i64, false, Some(format_api_errors(&errors))),
        }
    };

    let last_page = last_page_for(total, per_page).min(max_page);
    let fields = build_field_meta(&resource_def, &[], None);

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
                "reveal": sensitive::reveal_allowed(reveal),
            }),
            revealAllowed => sensitive::reveal_allowed(true),
            revealed => sensitive::reveal_allowed(reveal),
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

    let fields = build_field_meta(&resource_def, writable, None);
    let relation_options = load_relation_options(&resource_def, &snapshot, &caller, None).await?;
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
            revealAllowed => sensitive::reveal_allowed(true),
            revealed => false,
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
    let body = jsonapi_body(&resource_def, None, input.attributes)?;

    let access = match Grant::check(Arc::clone(&resource_def), Action::Create, caller, false).map_err(ApiErrors::from) {
        Ok(grant) => match grant.write(Mode::Create, None, Some(&body)).await {
            Ok(access) => access,
            Err(WriteFailure::Api(errors)) => invalid!(record => format_api_errors(&errors)),
            Err(WriteFailure::Server(error)) => return Err(error),
        },
        Err(errors) => invalid!(record => format_api_errors(&errors)),
    };

    let (statement, attributes) = access.insert()?;
    let row = statement.query()?.use_write_connection().select_one().await?;
    let saved = match document::saved_record(&access.resource, attributes, row.as_ref(), access.reveal)? {
        Ok(doc) => doc,
        Err(error) => invalid!(record => error.detail),
    };

    let id = saved_id(&saved)?;
    ledger::record_change(RecordChange::Created, &resource_def, id, attributes).await?;
    inertia::flash("toast", format!("Created record in `{}`.", resource_model.name))?;

    Ok(Redirect::to(format!(
        "/console/resources/{}/records/{id}",
        resource_model.name
    )))
}

pub async fn edit(
    Authenticated(user): Authenticated<User>,
    Params((name, raw_id)): Params<(String, String)>,
    Query(query): Query<RecordRevealQuery>,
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

    let reveal = is_reveal_requested(query.reveal.as_deref(), query.reveal_sensitive.as_deref());
    let access = Grant::check(Arc::clone(&resource_def), Action::Read, caller.clone(), true)
        .map_err(|_| laravel::abort_with(403, "Your role does not allow viewing this record."))?
        .show(id, reveal.then_some("reveal=true"))
        .map_err(|_| laravel::abort(400))?;

    let row = access.show()?.query()?.select_one().await?;
    let found = document::found(&access.resource, row.as_ref(), access.reveal)?.ok_or_else(|| laravel::abort(404))?;
    let current = found["data"]["attributes"].as_object();
    let fields = build_field_meta(&resource_def, writable, current);

    let relation_options = load_relation_options(&resource_def, &snapshot, &caller, current).await?;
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
            revealAllowed => sensitive::reveal_allowed(true),
            revealed => access.reveal,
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
    let previous = readable_attributes(&resource_def, caller.clone(), id).await?;
    let body = jsonapi_body(&resource_def, Some(id), input.attributes)?;

    let access = match Grant::check(Arc::clone(&resource_def), Action::Update, caller, true).map_err(ApiErrors::from) {
        Ok(grant) => match grant.write(Mode::Patch, Some(id), Some(&body)).await {
            Ok(access) => access,
            Err(WriteFailure::Api(errors)) => invalid!(record => format_api_errors(&errors)),
            Err(WriteFailure::Server(error)) => return Err(error),
        },
        Err(errors) => invalid!(record => format_api_errors(&errors)),
    };

    let (statement, attributes) = access.update()?;
    let row = statement.query()?.use_write_connection().select_one().await?;
    let saved = match document::saved_record(&access.resource, attributes, row.as_ref(), access.reveal)? {
        Ok(doc) => doc,
        Err(error) => invalid!(record => error.detail),
    };

    record_update(
        &resource_def,
        id,
        attribute_changes(
            &resource_def,
            previous.as_ref(),
            saved["data"]["attributes"].as_object(),
        ),
    )
    .await?;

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
    let previous = readable_attributes(&resource_def, caller.clone(), id).await?;
    let access = Grant::check(Arc::clone(&resource_def), Action::Delete, caller, true)
        .map_err(|_| laravel::abort_with(403, "Your role does not allow deleting this record."))?
        .delete(id);

    let deleted = access.delete()?.query()?.update_returning().await?;
    if deleted.is_none() {
        return Err(laravel::abort(404));
    }

    let attributes = previous.unwrap_or_default();
    ledger::record_change(RecordChange::Deleted, &resource_def, id, &attributes).await?;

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

pub(crate) async fn caller_for(user: &User) -> laravel::Result<Caller> {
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

fn build_field_meta(
    resource: &ResourceDef,
    writable: &[String],
    current: Option<&Map<String, Value>>,
) -> Vec<RecordFieldMeta> {
    let writable: HashSet<&str> = writable.iter().map(String::as_str).collect();
    let mut fields = resource
        .fields
        .iter()
        .map(|field| {
            field_meta(
                field,
                &writable,
                current.and_then(|attributes| attributes.get(&field.name)),
            )
        })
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

fn field_meta(field: &FieldDef, writable: &HashSet<&str>, current: Option<&Value>) -> RecordFieldMeta {
    let enum_values = picker_enum_values(field, current);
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
        sensitive: field.sensitive,
        default_value: field.default_value.clone(),
        enum_values,
        relation_resource,
        relation_type,
        section: field.section.clone(),
        position: field.position,
        writable: writable.contains(field.name.as_str()),
    }
}

/// Enum picker options: `enum_values` ∩ binding `one_of`, plus the stored value on edit.
fn picker_enum_values(field: &FieldDef, current: Option<&Value>) -> Vec<String> {
    let allowed = field
        .validations
        .get("one_of")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).collect::<Vec<_>>());
    let current = current.and_then(Value::as_str);
    let writable = |value: &str| match &allowed {
        Some(allowed) => allowed.contains(&value),
        None => true,
    };

    let mut values = field
        .enum_values
        .iter()
        .filter(|value| writable(value) || current == Some(value.as_str()))
        .cloned()
        .collect::<Vec<_>>();

    if let Some(current) = current
        && !values.iter().any(|value| value == current)
    {
        values.push(current.to_string());
    }

    values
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

fn last_page_for(total: i64, per_page: i64) -> i64 {
    total
        .saturating_add(per_page.saturating_sub(1))
        .checked_div(per_page)
        .unwrap_or(1)
        .max(1)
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

fn jsonapi_body(resource: &ResourceDef, id: Option<Uuid>, attributes: Map<String, Value>) -> laravel::Result<Vec<u8>> {
    let mut data = Map::new();
    data.insert(String::from("type"), json!(resource.name));
    if let Some(id) = id {
        data.insert(String::from("id"), json!(id));
    }
    data.insert(String::from("attributes"), Value::Object(attributes));

    serde_json::to_vec(&json!({ "data": Value::Object(data) }))
        .map_err(|error| laravel::Error::msg(format!("could not encode the record body: {error}")))
}

fn format_api_errors(errors: &ApiErrors) -> String {
    errors
        .errors()
        .iter()
        .map(|error: &ApiError| error.detail.as_str())
        .collect::<Vec<_>>()
        .join("; ")
}

async fn list_records(
    resource: &Arc<ResourceDef>,
    caller: Caller,
    page: i64,
    per_page: i64,
    sort: Option<&str>,
    search: Option<&str>,
    reveal: bool,
) -> laravel::Result<Result<Value, ApiErrors>> {
    let offset = page.saturating_sub(1).saturating_mul(per_page).min(MAX_OFFSET);
    let mut params = Vec::with_capacity(4);
    params.push((String::from("_limit"), Param::Text(per_page.to_string())));
    params.push((String::from("_offset"), Param::Text(offset.to_string())));
    params.push((
        String::from("_sort"),
        Param::Text(sort.unwrap_or("-updated_at").to_string()),
    ));
    if reveal {
        params.push((String::from("reveal"), Param::Text(String::from("true"))));
    }

    list_page(resource, caller, params, search).await
}

fn is_reveal_requested(reveal: Option<&str>, reveal_sensitive: Option<&str>) -> bool {
    sensitive::requested(reveal) || sensitive::requested(reveal_sensitive)
}

/// A page of the records `caller` can read, or why there is none.
async fn list_page(
    resource: &Arc<ResourceDef>,
    caller: Caller,
    params: Vec<(String, Param)>,
    search: Option<&str>,
) -> laravel::Result<Result<Value, ApiErrors>> {
    let access = match Grant::check(Arc::clone(resource), Action::Read, caller, false)
        .map_err(ApiErrors::from)
        .and_then(|grant| grant.list_params(params))
    {
        Ok(access) => access,
        Err(errors) => return Ok(Err(errors)),
    };

    let Plan::List(query) = &access.plan else {
        return Err(laravel::Error::msg("the authorized plan does not match the handler"));
    };
    let search_any = search
        .map(|term| query::readable_contains_filters(&access.resource, &access.read.fields, term))
        .unwrap_or_default();
    let statement = sql::list_matching(
        &access.resource,
        query,
        &access.permission.filters,
        &access.claims,
        &search_any,
    );
    let rows = statement.query()?.select().await?;

    document::page(&access.resource, &rows, query, access.reveal).map(Ok)
}

/// The records each relation field can point at, limited to what `caller` can read.
async fn load_relation_options(
    resource: &ResourceDef,
    snapshot: &Snapshot,
    caller: &Caller,
    current: Option<&Map<String, Value>>,
) -> laravel::Result<BTreeMap<String, Vec<RelationOption>>> {
    let mut options = BTreeMap::new();
    let current_ids = current
        .map(|attributes| relation_ids(resource, attributes))
        .unwrap_or_default();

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

        let mut candidates = options_for_target(target, snapshot, caller, None).await?;

        if let Some(needed) = current_ids.get(target) {
            include_current_options(target, snapshot, caller, needed, &mut candidates).await?;
        }

        options.insert(target.to_string(), candidates);
    }

    Ok(options)
}

fn relation_ids(resource: &ResourceDef, attributes: &Map<String, Value>) -> BTreeMap<String, Vec<String>> {
    let mut ids = BTreeMap::<String, Vec<String>>::new();

    for field in &resource.fields {
        if field.kind != FieldKind::Relation {
            continue;
        }
        let Some(target) = field.relation.as_ref().map(|relation| relation.resource.clone()) else {
            continue;
        };
        let Some(value) = attributes.get(&field.name) else {
            continue;
        };

        let entry = ids.entry(target).or_default();
        match value {
            Value::String(id) if !id.is_empty() => entry.push(id.clone()),
            Value::Array(items) => {
                for item in items {
                    if let Some(id) = item.as_str().filter(|id| !id.is_empty()) {
                        entry.push(id.to_string());
                    }
                }
            }
            _ => {}
        }
    }

    ids
}

async fn include_current_options(
    target: &str,
    snapshot: &Snapshot,
    caller: &Caller,
    needed: &[String],
    candidates: &mut Vec<RelationOption>,
) -> laravel::Result<()> {
    let present: HashSet<&str> = candidates.iter().map(|option| option.id.as_str()).collect();
    let mut seen = HashSet::new();
    let missing: Vec<&str> = needed
        .iter()
        .map(String::as_str)
        .filter(|id| !present.contains(id) && seen.insert(*id))
        .collect();

    for id in missing {
        let option = if target == AUTH_USERS {
            user_option(id).await?
        } else if let Some(resource) = snapshot.resource(target) {
            related_option(&resource, caller, id).await?
        } else {
            None
        };

        if let Some(option) = option {
            candidates.push(option);
        }
    }

    Ok(())
}

async fn user_option(id: &str) -> laravel::Result<Option<RelationOption>> {
    // INTENTIONAL: a stored user id that is not a UUID is not a picker option.
    let Ok(uuid) = id.parse::<Uuid>() else {
        return Ok(None);
    };
    let Some(user) = User::query().filter(User::id.eq(uuid)).first().await? else {
        return Ok(None);
    };

    Ok(Some(RelationOption {
        id: user.id.to_string(),
        label: format!("{} ({})", user.name, user.email),
    }))
}

async fn related_option(
    resource: &Arc<ResourceDef>,
    caller: &Caller,
    id: &str,
) -> laravel::Result<Option<RelationOption>> {
    // INTENTIONAL: a stored relation id that does not parse is not a picker option.
    let Ok(uuid) = record_id(resource, id) else {
        return Ok(None);
    };
    // INTENTIONAL: a missing read grant or unreadable row means this id is not a picker option.
    let Ok(grant) = Grant::check(Arc::clone(resource), Action::Read, caller.clone(), true) else {
        return Ok(None);
    };
    let Ok(access) = grant.show(uuid, None) else {
        return Ok(None);
    };
    let row = access.show()?.query()?.select_one().await?;
    let Some(found) = document::found(&access.resource, row.as_ref(), access.reveal)? else {
        return Ok(None);
    };
    let Some(found_id) = found["data"]["id"].as_str() else {
        return Ok(None);
    };
    let attributes = found["data"]["attributes"].as_object();

    Ok(Some(RelationOption {
        id: found_id.to_string(),
        label: relation_label(found_id, attributes),
    }))
}

pub(crate) async fn search_relation_options(
    resource: &ResourceDef,
    snapshot: &Snapshot,
    caller: &Caller,
    target: &str,
    search: Option<&str>,
    current: Option<&Map<String, Value>>,
) -> laravel::Result<Vec<RelationOption>> {
    let mut candidates = options_for_target(target, snapshot, caller, search).await?;
    if let Some(needed) = current
        .map(|attributes| relation_ids(resource, attributes))
        .and_then(|ids| ids.get(target).cloned())
    {
        include_current_options(target, snapshot, caller, &needed, &mut candidates).await?;
    }
    Ok(candidates)
}

async fn options_for_target(
    target: &str,
    snapshot: &Snapshot,
    caller: &Caller,
    search: Option<&str>,
) -> laravel::Result<Vec<RelationOption>> {
    if target == AUTH_USERS {
        return user_options(search).await;
    }

    match snapshot.resource(target) {
        Some(target_def) => readable_options(&target_def, caller, search).await,
        None => Ok(Vec::new()),
    }
}

async fn user_options(search: Option<&str>) -> laravel::Result<Vec<RelationOption>> {
    let mut query = User::query().order_by(User::name).limit(100);
    if let Some(term) = search.map(str::trim).filter(|term| !term.is_empty()) {
        query = query.filter(User::name.contains(term) | User::email.contains(term));
    }

    match query.get().await {
        Ok(users) => Ok(users
            .into_iter()
            .map(|user| RelationOption {
                id: user.id.to_string(),
                label: format!("{} ({})", user.name, user.email),
            })
            .collect()),
        Err(error) => {
            tracing::warn!(target = AUTH_USERS, %error, "failed to load user options for relation field");
            Ok(Vec::new())
        }
    }
}

/// Recent readable records of `resource`, labelled for relation pickers.
///
/// Labels use the first naming field the caller can read, or the id.
async fn readable_options(
    resource: &Arc<ResourceDef>,
    caller: &Caller,
    search: Option<&str>,
) -> laravel::Result<Vec<RelationOption>> {
    if !table_exists(&resource.name).await {
        return Ok(Vec::new());
    }

    let params = vec![
        (String::from("_limit"), Param::Text(String::from("100"))),
        (String::from("_sort"), Param::Text(String::from("-updated_at"))),
    ];
    // INTENTIONAL: a missing read grant yields no relation options rather than failing the editor.
    let Ok(page) = list_page(resource, caller.clone(), params, search).await? else {
        return Ok(Vec::new());
    };

    Ok(parse_record_rows(&page["data"])
        .into_iter()
        .map(|RecordRow { id, attributes }| RelationOption {
            label: relation_label(&id, Some(&attributes)),
            id,
        })
        .collect())
}

fn relation_label(id: &str, attributes: Option<&Map<String, Value>>) -> String {
    attributes
        .and_then(|attributes| {
            ["title", "name", "full_name", "subject", "sku", "slug", "email", "label"]
                .iter()
                .find_map(|key| attributes.get(*key).and_then(Value::as_str))
        })
        .map_or_else(
            || id.to_string(),
            |text| format!("{text} ({})", id.get(..8).unwrap_or(id)),
        )
}

async fn readable_attributes(
    resource: &Arc<ResourceDef>,
    caller: Caller,
    id: Uuid,
) -> laravel::Result<Option<Map<String, Value>>> {
    // INTENTIONAL: update/delete still proceed when the previous row cannot be read for the ledger diff.
    let Ok(grant) = Grant::check(Arc::clone(resource), Action::Read, caller, true) else {
        return Ok(None);
    };
    let Ok(access) = grant.show(id, None) else {
        return Ok(None);
    };
    let row = access.show()?.query()?.select_one().await?;
    let Some(found) = document::found(&access.resource, row.as_ref(), access.reveal)? else {
        return Ok(None);
    };

    Ok(found["data"]["attributes"].as_object().cloned())
}

fn saved_id(document: &Value) -> laravel::Result<Uuid> {
    document["data"]["id"]
        .as_str()
        .ok_or_else(|| laravel::Error::msg("a write saved no row"))?
        .parse()
        .map_err(|_| laravel::Error::msg("a write saved no row"))
}

async fn record_update(resource: &ResourceDef, id: Uuid, changes: Map<String, Value>) -> laravel::Result<()> {
    let id = id.to_string();
    ledger::record(
        Entry::new("record.updated")
            .object(json!({ "type": "record", "id": id, "label": resource.name }))
            .scoped("record_id", &id)
            .scoped("resource", &resource.name)
            .scoped("resource_id", resource.id.to_string())
            .data(json!({
                "resource": resource.name,
                "changes": changes,
            })),
    )
    .await?;

    Ok(())
}

fn attribute_changes(
    resource: &ResourceDef,
    previous: Option<&Map<String, Value>>,
    current: Option<&Map<String, Value>>,
) -> Map<String, Value> {
    let mut changes = Map::new();
    let empty = Map::new();
    let previous = previous.unwrap_or(&empty);
    let current = current.unwrap_or(&empty);

    for (name, new) in current {
        if resource.field(name).is_some_and(|field| field.sensitive)
            || is_secret_attribute(name)
            || matches!(name.as_str(), "created_at" | "updated_at")
        {
            continue;
        }

        let old = previous.get(name).unwrap_or(&Value::Null);
        if old != new {
            changes.insert(name.clone(), json!({ "old": old, "new": new }));
        }
    }

    changes
}

fn is_secret_attribute(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("password") || name.contains("secret") || name.contains("token")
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
