use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::actions::fields::AUTH_USERS;
use crate::actions::records;
use crate::http::handlers::console::resources::{find_resource_or_404, readable_record_count, table_exists};
use crate::models::{Permission, Resource, Role, User};
use crate::support::api::authorized::{Caller, Grant, Plan, record_id};
use crate::support::api::document;
use crate::support::api::query::{ListQuery, MAX_OFFSET};
use crate::support::api::sql;
use crate::support::api::write::{Mode, WriteFailure};
use crate::support::api::{ApiError, ApiErrors};
use crate::support::authz::Action;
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

    let caller = Caller::for_user(&user).await?;
    let capabilities = capabilities_for(&resource_def, &caller);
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
                        caller.clone(),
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

    let record_count = if search.is_none() && error_message.is_none() {
        total
    } else {
        readable_record_count(&resource_def, caller).await?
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

    let caller = Caller::for_user(&user).await?;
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

    let caller = Caller::for_user(&user).await?;
    let body = jsonapi_body(&resource_def, None, input.attributes)?;

    let access = match Grant::check(Arc::clone(&resource_def), Action::Create, caller, false).map_err(ApiErrors::from) {
        Ok(grant) => match grant.write(Mode::Create, None, Some(&body)).await {
            Ok(access) => access,
            Err(WriteFailure::Api(errors)) => invalid!(record => format_api_errors(&errors)),
            Err(WriteFailure::Server(error)) => return Err(error),
        },
        Err(errors) => invalid!(record => format_api_errors(&errors)),
    };

    let saved = match records::create(&access).await? {
        Ok(doc) => doc,
        Err(error) => invalid!(record => error.detail),
    };

    let id = saved["data"]["id"]
        .as_str()
        .ok_or_else(|| laravel::Error::msg("a write saved no row"))?;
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
    let caller = Caller::for_user(&user).await?;
    let capabilities = capabilities_for(&resource_def, &caller);

    let update_grant = resource_def.grant(Action::Update, &caller.role_ids);
    let writable = update_grant.as_ref().map_or(&[][..], |grant| grant.fields.as_slice());

    let reveal = is_reveal_requested(query.reveal.as_deref(), query.reveal_sensitive.as_deref());
    let access = Grant::check(Arc::clone(&resource_def), Action::Read, caller.clone(), true)
        .map_err(|_| laravel::abort_with(403, "Your role does not allow viewing this record."))?
        .show(id, reveal.then_some("reveal=true"))
        .map_err(|_| laravel::abort(400))?;

    let found = records::show(&access).await?.ok_or_else(|| laravel::abort(404))?;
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
    let caller = Caller::for_user(&user).await?;
    let body = jsonapi_body(&resource_def, Some(id), input.attributes)?;

    let access = match Grant::check(Arc::clone(&resource_def), Action::Update, caller, true).map_err(ApiErrors::from) {
        Ok(grant) => match grant.write(Mode::Patch, Some(id), Some(&body)).await {
            Ok(access) => access,
            Err(WriteFailure::Api(errors)) => invalid!(record => format_api_errors(&errors)),
            Err(WriteFailure::Server(error)) => return Err(error),
        },
        Err(errors) => invalid!(record => format_api_errors(&errors)),
    };

    if let Err(error) = records::update(&access).await? {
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
    let caller = Caller::for_user(&user).await?;
    let access = Grant::check(Arc::clone(&resource_def), Action::Delete, caller, true)
        .map_err(|_| laravel::abort_with(403, "Your role does not allow deleting this record."))?
        .delete(id);

    if !records::delete(&access).await? {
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
    let query = ListQuery::builder()
        .limit(per_page)
        .offset(offset)
        .sort(sort.unwrap_or("-updated_at").to_string())
        .reveal(reveal)
        .search(search);

    let access = match Grant::check(Arc::clone(resource), Action::Read, caller, false)
        .map_err(ApiErrors::from)
        .and_then(|grant| grant.list_with(query))
    {
        Ok(access) => access,
        Err(errors) => return Ok(Err(errors)),
    };

    records::list(&access).await.map(Ok)
}

fn is_reveal_requested(reveal: Option<&str>, reveal_sensitive: Option<&str>) -> bool {
    sensitive::requested(reveal) || sensitive::requested(reveal_sensitive)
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
    // INTENTIONAL: a stored relation id that is not a UUID is not a picker option.
    let missing: Vec<Uuid> = needed
        .iter()
        .map(String::as_str)
        .filter(|id| !present.contains(id))
        .filter_map(|id| id.parse().ok())
        .filter(|id| seen.insert(*id))
        .collect();

    if missing.is_empty() {
        return Ok(());
    }

    let mut found = if target == AUTH_USERS {
        user_options_by_id(&missing).await?
    } else if let Some(resource) = snapshot.resource(target) {
        related_options(&resource, caller, &missing).await?
    } else {
        return Ok(());
    };

    candidates.extend(missing.iter().filter_map(|id| found.remove(id)));

    Ok(())
}

async fn user_options_by_id(ids: &[Uuid]) -> laravel::Result<HashMap<Uuid, RelationOption>> {
    let users = User::query().filter(User::id.is_in(ids)).get().await?;

    Ok(users
        .into_iter()
        .map(|user| {
            let option = RelationOption {
                id: user.id.to_string(),
                label: format!("{} ({})", user.name, user.email),
            };
            (user.id, option)
        })
        .collect())
}

async fn related_options(
    resource: &Arc<ResourceDef>,
    caller: &Caller,
    ids: &[Uuid],
) -> laravel::Result<HashMap<Uuid, RelationOption>> {
    let mut options = HashMap::with_capacity(ids.len());
    let Some(first) = ids.first() else {
        return Ok(options);
    };
    // INTENTIONAL: a missing read grant or unreadable row means this id is not a picker option.
    let Ok(grant) = Grant::check(Arc::clone(resource), Action::Read, caller.clone(), true) else {
        return Ok(options);
    };
    let Ok(access) = grant.show(*first, None) else {
        return Ok(options);
    };
    let Plan::Show { fields, .. } = &access.plan else {
        return Ok(options);
    };

    let rows = sql::show_many(&access.resource, ids, fields, &access.row_filters(), &access.claims)
        .query()?
        .select()
        .await?;

    for row in &rows {
        let id = row.try_get::<Uuid>("id")?;
        if let Some(found) = document::object(&access.resource, row, access.reveal)? {
            options.insert(id, related_option(&found));
        }
    }

    Ok(options)
}

fn related_option(record: &Value) -> RelationOption {
    let id = record["id"].as_str().unwrap_or_default();

    RelationOption {
        id: id.to_string(),
        label: relation_label(id, record["attributes"].as_object()),
    }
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

    let query = ListQuery::builder()
        .limit(100)
        .sort(String::from("-updated_at"))
        .search(search);
    // INTENTIONAL: a missing read grant yields no relation options rather than failing the editor.
    let Ok(access) = Grant::check(Arc::clone(resource), Action::Read, caller.clone(), false)
        .map_err(ApiErrors::from)
        .and_then(|grant| grant.list_with(query))
    else {
        return Ok(Vec::new());
    };
    let Plan::List(query) = &access.plan else {
        return Ok(Vec::new());
    };

    let rows = sql::page_matching(&access.resource, query, &access.permission.filters, &access.claims)
        .query()?
        .select()
        .await?;

    let mut options = Vec::with_capacity(rows.len());
    for row in &rows {
        if let Some(record) = document::object(&access.resource, row, access.reveal)? {
            options.push(related_option(&record));
        }
    }

    Ok(options)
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
