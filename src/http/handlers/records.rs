//! The `/v1/{resource}` endpoints. The authorization middleware has already authenticated the
//! caller, checked the permission and validated the request, so each handler runs one statement
//! and describes its outcome.

use laravel::db::Row;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value};

use crate::models::User;
use crate::support::api::authorized::{Authorized, Plan};
use crate::support::api::document;
use crate::support::api::sql;
use crate::support::ledger::{self, RecordChange, Source};
use crate::support::registry::Registry;
use crate::support::tokens::Principal;

pub async fn options_collection(Params(resource): Params<String>) -> laravel::Result<Response> {
    options_allow(&resource, false).await
}

pub async fn options_member(Params((resource, _id)): Params<(String, String)>) -> laravel::Result<Response> {
    options_allow(&resource, true).await
}

async fn options_allow(name: &str, member: bool) -> laravel::Result<Response> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource) = snapshot.resource(name).filter(|resource| resource.enabled) else {
        return Err(laravel::abort(404));
    };

    let allow = match (member, resource.read_only) {
        (false, true) => "GET, HEAD",
        (false, false) => "GET, HEAD, POST",
        (true, true) => "GET, HEAD",
        (true, false) => "DELETE, GET, HEAD, PATCH, PUT",
    };

    Ok((StatusCode::OK, "").into_response().with_header("allow", allow))
}

pub async fn index(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let (statement, query) = access.list()?;
    let rows = statement.query()?.select().await?;

    document::collection(&access.resource, &rows, query, access.reveal)
}

pub async fn show(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let row = access.show()?.query()?.select_one().await?;

    document::record(&access.resource, row.as_ref(), access.reveal)
}

pub async fn store(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let (statement, attributes) = access.insert()?;
    let row = statement.query()?.use_write_connection().select_one().await?;

    if let Some(id) = saved_id(row.as_ref())? {
        attribute_api(&request).await?;
        ledger::record_change(RecordChange::Created, &access.resource, id, attributes).await?;
    }

    document::saved(
        &access.resource,
        attributes,
        row.as_ref(),
        StatusCode::CREATED,
        access.reveal,
    )
}

/// `PUT` replaces the attributes the caller may write; `PATCH` merges the ones sent.
pub async fn update(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let (statement, attributes) = access.update()?;
    let row = statement.query()?.use_write_connection().select_one().await?;

    if let Some(id) = saved_id(row.as_ref())? {
        attribute_api(&request).await?;
        ledger::record_change(RecordChange::Updated, &access.resource, id, attributes).await?;
    }

    document::saved(
        &access.resource,
        attributes,
        row.as_ref(),
        StatusCode::OK,
        access.reveal,
    )
}

pub async fn destroy(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let Plan::Delete { id } = &access.plan else {
        return Err(laravel::Error::msg("the authorized plan does not match the handler"));
    };
    let id = *id;
    let attributes = live_attributes(access, id).await?;
    let deleted = access.delete()?.query()?.update_returning().await?;

    match deleted {
        Some(_) => {
            attribute_api(&request).await?;
            ledger::record_change(RecordChange::Deleted, &access.resource, id, &attributes).await?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        None => Ok(document::not_found(&access.resource)),
    }
}

/// The id of a successful write, or `None` when it missed or conflicted.
fn saved_id(row: Option<&Row>) -> laravel::Result<Option<Uuid>> {
    let Some(row) = row else {
        return Ok(None);
    };

    if row.try_get::<i64>("found")? == 0 || row.try_get::<i64>("conflicts")? > 0 {
        return Ok(None);
    }

    row.try_get::<Option<Uuid>>("id")
}

async fn live_attributes(access: &Authorized, id: Uuid) -> laravel::Result<Map<String, Value>> {
    let fields = access
        .resource
        .fields
        .iter()
        .map(|field| field.name.clone())
        .collect::<Vec<_>>();
    let row = sql::show(&access.resource, id, &fields, &access.row_filters(), &access.claims)
        .query()?
        .select_one()
        .await?;

    match row {
        Some(row) => match row.try_get::<Value>("attrs")? {
            Value::Object(mut attributes) => {
                crate::support::sensitive::decrypt_attributes(&access.resource, &mut attributes)?;
                Ok(attributes)
            }
            _ => Ok(Map::new()),
        },
        None => Ok(Map::new()),
    }
}

/// Attribute this write to the API and, when present, the bearer user.
async fn attribute_api(request: &Request) -> laravel::Result<()> {
    ledger::source(Source::Api);

    // INTENTIONAL: anonymous /v1 writes have no Principal; authorize_resource stores one only for bearer callers.
    let Ok(principal) = Principal::of(request) else {
        return Ok(());
    };
    let user = User::query()
        .filter(User::id.eq(principal.user_id))
        .first_or_fail()
        .await?;

    ledger::acting_as(&user).await
}
