//! Admin CRUD handlers for `/fields`.
//!
//! Each handler extracts the [`shared::Database`] port (via `State`, so the
//! crate composes into any app state that can yield one) to drive the
//! repository; mutating handlers also extract a [`kernel::Pool`] for the
//! best-effort ledger audit. Responses are JSON:API documents built with the
//! shared [`validation`] helpers; inputs are parsed + validated by the
//! [`Valid`](validation::Valid) extractor.

use std::sync::Arc;

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{CreateField, Database, FieldRow, Fields, FieldsFilter, UpdateField};
use kernel::Pool;
use ledger::{Actor, AppendRecord, Entity, Ledger, PostgresLedger};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, Valid};

use crate::error::Error;
use crate::inputs::{CreateFieldInput, UpdateFieldInput};

/// Append a best-effort audit entry for a field mutation. The subject is the
/// admin resolved by the parent router and stashed as a [`ledger::Actor`]
/// request extension. Ledger failures are logged and swallowed.
async fn audit(pool: &Pool, actor: Option<Actor>, action: &str, id: String, after: Option<Value>) {
    let result = PostgresLedger::new(pool.clone())
        .append(AppendRecord {
            action: action.to_owned(),
            subject: actor.map(|a| a.0),
            object: Some(Entity {
                kind: "field".to_owned(),
                id,
                label: None,
            }),
            data: after.map(|v| json!({ "after": v })),
            ..Default::default()
        })
        .await;
    if let Err(err) = result {
        tracing::warn!(error = %err, action, "ledger append failed");
    }
}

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
    State(db): State<Arc<dyn Database>>,
    Query(q): Query<ListQuery>,
) -> Result<impl IntoResponse, Error> {
    let rows = Fields::new(db)
        .list(FieldsFilter {
            resource_id: q.resource_id,
        })
        .await?;
    let data: Vec<Value> = rows.iter().map(to_resource).collect();
    Ok(Document::new(data))
}

pub(crate) async fn show(
    State(db): State<Arc<dyn Database>>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, Error> {
    let row = Fields::new(db).get(id).await?.ok_or(Error::NotFound)?;
    Ok(Document::new(to_resource(&row)))
}

pub(crate) async fn store(
    State(db): State<Arc<dyn Database>>,
    State(pool): State<Pool>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreateFieldInput>,
) -> Result<impl IntoResponse, Error> {
    let enum_values = match body.enum_values.as_ref() {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.as_ref().map(|v| Value::Array(v.clone()));

    let row = Fields::new(db)
        .create(CreateField {
            resource_id: body.resource_id,
            name: body.name,
            field_type: body.field_type,
            required: body.required,
            sortable: body.sortable,
            searchable: body.searchable,
            is_unique: body.unique,
            display_name: body.display_name,
            description: body.description,
            content_type: body.content_type,
            default_value: body.default_value,
            enum_values,
            validations,
            generated_from: body.generated_from,
            relations: body.relations,
        })
        .await?;
    audit(
        &pool,
        actor.map(|Extension(a)| a),
        "field.created",
        row.id.to_string(),
        serde_json::to_value(&row).ok(),
    )
    .await;
    Ok(Document::new(to_resource(&row)).into_response_with(StatusCode::CREATED))
}

pub(crate) async fn update(
    State(db): State<Arc<dyn Database>>,
    State(pool): State<Pool>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateFieldInput>,
) -> Result<impl IntoResponse, Error> {
    let enum_values = match body.enum_values.as_ref() {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.as_ref().map(|v| Value::Array(v.clone()));

    let row = Fields::new(db)
        .update(
            id,
            UpdateField {
                field_type: body.field_type,
                required: body.required,
                sortable: body.sortable,
                searchable: body.searchable,
                is_unique: body.unique,
                display_name: body.display_name,
                description: body.description,
                content_type: body.content_type,
                default_value: body.default_value,
                enum_values,
                validations,
                generated_from: body.generated_from,
                relations: body.relations,
            },
        )
        .await?
        .ok_or(Error::NotFound)?;
    audit(
        &pool,
        actor.map(|Extension(a)| a),
        "field.updated",
        row.id.to_string(),
        serde_json::to_value(&row).ok(),
    )
    .await;
    Ok(Document::new(to_resource(&row)))
}

pub(crate) async fn destroy(
    State(db): State<Arc<dyn Database>>,
    State(pool): State<Pool>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Error> {
    if Fields::new(db).delete(id).await? {
        audit(
            &pool,
            actor.map(|Extension(a)| a),
            "field.deleted",
            id.to_string(),
            None,
        )
        .await;
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Error::NotFound)
    }
}
