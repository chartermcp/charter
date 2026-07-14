use chrono::{DateTime, Utc};
use db::safe_table_name;

use reqwest::Method;
use serde_json::Value;
use sqlx::{AssertSqlSafe, postgres::PgPoolOptions, types::Json as SqlxJson};
use std::{io, ops::Deref};
use uuid::Uuid;

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::{Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get},
};

use serde::{Deserialize, Serialize};

enum ApiError {
    Unauthorized,
    Forbidden,
    NotFound,
    Database(sqlx::Error),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            ApiError::Unauthorized => {
                (StatusCode::UNAUTHORIZED, "invalid authorization").into_response()
            }
            ApiError::Forbidden => (StatusCode::FORBIDDEN, "forbidden").into_response(),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "resource not found").into_response(),
            ApiError::Database(err) => {
                eprintln!("{:?}", err);
                (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
            }
        }
    }
}

#[derive(Clone, Debug)]
struct AuthUser {
    id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
struct ResourceRow {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub read_only: bool,
    pub allow_anonymous_access: bool,
}

async fn resource_middleware(
    State(state): State<AppState>,
    Path(params): Path<std::collections::HashMap<String, String>>,
    mut request: Request<axum::body::Body>,
    next: Next,
) -> Result<Response, ApiError> {
    let Some(resource) = params.get("resource") else {
        return Err(ApiError::NotFound);
    };

    // get the action based on the request method
    let _action = match *request.method() {
        Method::GET => "read",
        Method::POST => "create",
        Method::PUT => "update",
        Method::DELETE => "delete",
        _ => {
            return Err(ApiError::Unauthorized);
        }
    };

    // next write one sql query to get the resource, check if it exists and is enabled, then look for the role by name based on the user
    // and check if the role has the required permissions. Writing this as one querry is more efficient than making multiple calls to the database.
    // and if the role does not have the required permissions, return an error and abort the request.

    let row = sqlx::query_as::<_, ResourceRow>(
        r#"
        SELECT id, name, enabled, read_only, allow_anonymous_access
        FROM "resources"
        WHERE enabled = TRUE AND name = $1
        JOIN "roles" ON "roles".name = $2
        AND "roles".id IN (
            SELECT role_id
            FROM "permissions"
            WHERE resource_id = "resources".id
        )
        "#,
    )
    .bind(resource)
    .bind("agent")
    .fetch_one(&state.db)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => ApiError::NotFound,
        other => ApiError::Database(other),
    })?;

    if !row.enabled {
        return Err(ApiError::Forbidden);
    }

    request.extensions_mut().insert(row);

    Ok(next.run(request).await)
}

/// A JSON API wrapper for resource responses.
struct ResourceResponse {
    data: serde_json::Value,
}

async fn auth_middleware(
    State(_state): State<AppState>,
    mut request: Request<axum::body::Body>,
    next: Next,
) -> Result<Response, ApiError> {
    let header = request
        .headers()
        .get("Authorization")
        .and_then(|v| v.to_str().ok());

    let Some(header) = header else {
        return Err(ApiError::Unauthorized);
    };

    let Some(token) = header.strip_prefix("Bearer ") else {
        return Err(ApiError::Unauthorized);
    };

    // Lookup token
    if token == "123456" {
        let user = AuthUser {
            id: "1".to_string(),
            //role: "admin".to_string(),
        };
        request.extensions_mut().insert(user);
    } else {
        return Err(ApiError::Unauthorized);
    }

    // let user = sqlx::query_as!(
    //     AuthUser,
    //     r#"
    //     SELECT
    //         reference_id as id,
    //         role
    //     FROM api_keys
    //     WHERE token = $1
    //     AND expires_at > NOW()
    //     "#,
    //     token
    // )
    // .fetch_optional(&state.db)
    // .await
    // .map_err(ApiError::Database)?;

    Ok(next.run(request).await)
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
struct RecordRow {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub data: SqlxJson<Value>,
}

async fn destroy(
    Extension(auth): Extension<AuthUser>,
    State(state): State<AppState>,
    Path((resource, id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let table = safe_table_name(&resource);

    let Ok(id) = Uuid::parse_str(&id) else {
        return Err(ApiError::NotFound);
    };

    let sql = AssertSqlSafe(format!(
        r#"
        UPDATE "{table}"
        SET deleted_at = NOW()
        WHERE id = $1
        AND deleted_at IS NULL
        "#
    ));

    let _rows = sqlx::query_as::<_, RecordRow>(sql)
        .bind(id)
        .fetch_all(&state.db)
        .await
        .map_err(ApiError::Database)?;

    // return no content
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn show(
    Extension(auth): Extension<AuthUser>,
    State(state): State<AppState>,
    Path((resource, id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let table = safe_table_name(&resource);

    let Ok(id) = Uuid::parse_str(&id) else {
        return Err(ApiError::NotFound);
    };

    let sql = AssertSqlSafe(format!(
        r#"
        SELECT id, created_at, updated_at, deleted_at, data
        FROM "{table}"
        WHERE id = $1
        AND deleted_at IS NULL
        "#
    ));

    let rows = sqlx::query_as::<_, RecordRow>(sql)
        .bind(id)
        .fetch_all(&state.db)
        .await
        .map_err(ApiError::Database)?;

    Ok(Json(rows).into_response())
}

async fn index(
    Extension(auth): Extension<AuthUser>,
    State(state): State<AppState>,
    Path(resource): Path<String>,
) -> Result<Response, ApiError> {
    let table = safe_table_name(&resource);

    let sql = AssertSqlSafe(format!(
        r#"
        SELECT id, created_at, updated_at, deleted_at, data
        FROM "{table}"
        "#
    ));

    let rows = sqlx::query_as::<_, RecordRow>(sql)
        .fetch_all(&state.db)
        .await
        .map_err(ApiError::Database)?;

    Ok(Json(rows).into_response())
}

#[derive(Clone)]
struct AppState {
    db: sqlx::postgres::PgPool,
}

pub(crate) async fn run(_addr: &str, _start: bool, _setup_token: Option<String>) -> io::Result<()> {
    let url = match std::env::var("DATABASE_URL") {
        Ok(url) => url,
        Err(_) => return Err(io::Error::new(io::ErrorKind::Other, "DATABASE_URL not set")),
    };

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e));

    let state = AppState { db: pool? };

    let v1 = Router::new()
        .route("/{resource}", get(index))
        .route("/{resource}/{id}", get(show))
        .route("/{resource}/{id}", delete(destroy))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resource_middleware,
        ))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000")
        .await
        .unwrap();

    let serve = axum::serve(listener, v1).await;
    serve
}
