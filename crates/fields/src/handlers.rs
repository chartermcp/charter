//! Admin CRUD handlers for `/fields`.
//!
//! Each handler extracts the [`FieldService`](crate::FieldService) (via `State`,
//! so the crate composes into any app state that can yield one) and stays thin:
//! parse + validate input, call one service method, format the JSON:API
//! response. Persistence wiring and the audit write live in the service.
//! Responses are JSON:API documents built with the shared [`validation`]
//! helpers; inputs are parsed + validated by the [`Valid`](validation::Valid)
//! extractor.

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{FieldRow, FieldsFilter};
use ledger::Actor;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, Valid};

use crate::error::Error;
use crate::inputs::{CreateFieldInput, UpdateFieldInput};
use crate::service::FieldService;

/// Build the JSON:API resource object for a field row, including the `resource`
/// relationship (which `validation::resource()` does not emit).
fn to_resource(f: &FieldRow) -> Value {
    json!({
        "type": crate::TYPE_NAME,
        "id": f.id.to_string(),
        "attributes": {
            "name": f.name,
            "type": f.field_type,
            "required": f.required,
            "sortable": f.sortable,
            "searchable": f.searchable,
            "unique": f.is_unique,
            "display_name": f.display_name,
            "description": f.description,
            "content_type": f.content_type,
            "default_value": f.default_value,
            "enum_values": f.enum_values,
            "validations": f.validations,
            "generated_from": f.generated_from,
            "relations": f.relations,
            "created_at": f.created_at,
            "updated_at": f.updated_at,
        },
        "relationships": {
            "resource": {
                "data": { "type": crate::RESOURCE_TYPE, "id": f.resource_id.to_string() }
            }
        }
    })
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    resource_id: Option<Uuid>,
}

pub(crate) async fn index(
    State(svc): State<FieldService>,
    Query(q): Query<ListQuery>,
) -> Result<impl IntoResponse, Error> {
    let rows = svc
        .list(FieldsFilter {
            resource_id: q.resource_id,
        })
        .await?;
    let data: Vec<Value> = rows.iter().map(to_resource).collect();
    Ok(Document::new(data))
}

pub(crate) async fn show(
    State(svc): State<FieldService>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, Error> {
    let row = svc.get(id).await?;
    Ok(Document::new(to_resource(&row)))
}

pub(crate) async fn store(
    State(svc): State<FieldService>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreateFieldInput>,
) -> Result<impl IntoResponse, Error> {
    let row = svc.create(body, actor.map(|Extension(a)| a)).await?;
    Ok(Document::new(to_resource(&row)).into_response_with(StatusCode::CREATED))
}

pub(crate) async fn update(
    State(svc): State<FieldService>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateFieldInput>,
) -> Result<impl IntoResponse, Error> {
    let row = svc.update(id, body, actor.map(|Extension(a)| a)).await?;
    Ok(Document::new(to_resource(&row)))
}

pub(crate) async fn destroy(
    State(svc): State<FieldService>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Error> {
    svc.delete(id, actor.map(|Extension(a)| a)).await?;
    Ok(StatusCode::NO_CONTENT)
}
