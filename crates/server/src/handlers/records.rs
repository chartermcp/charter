use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;
use crate::jsonapi::{JsonApiDocument, record_to_resource};
use crate::middleware::auth::AuthUser;
use crate::state::AppState;

pub(crate) async fn index(
    State(state): State<AppState>,
    Extension(_auth): Extension<AuthUser>,
    Path(resource): Path<String>,
) -> Result<Response, ApiError> {
    let records = state
        .db()
        .list(&resource, &db::DbListQuery::default())
        .await?;
    let doc = JsonApiDocument {
        data: records
            .into_iter()
            .map(|r| record_to_resource(&resource, r))
            .collect(),
    };
    Ok(axum::Json(doc).into_response())
}

pub(crate) async fn show(
    State(state): State<AppState>,
    Extension(_auth): Extension<AuthUser>,
    Path((resource, id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let Ok(id) = uuid::Uuid::parse_str(&id) else {
        return Err(ApiError::NotFound);
    };

    let Some(rec) = state.db().get(&resource, id).await? else {
        return Err(ApiError::NotFound);
    };

    Ok(axum::Json(JsonApiDocument {
        data: vec![record_to_resource(&resource, rec)],
    })
    .into_response())
}

pub(crate) async fn destroy(
    State(state): State<AppState>,
    Extension(_auth): Extension<AuthUser>,
    Path((resource, id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let Ok(id) = uuid::Uuid::parse_str(&id) else {
        return Err(ApiError::NotFound);
    };

    let deleted = state.db().delete(&resource, id).await?;

    if deleted {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }

    Err(ApiError::NotFound)
}
