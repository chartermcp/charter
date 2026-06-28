use chrono::{DateTime, Utc};
use db::safe_table_name;

use serde_json::Value;
use sqlx::{AssertSqlSafe, postgres::PgPoolOptions, types::Json as SqlxJson};
use std::io;
use uuid::Uuid;

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::{Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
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
    Path(resource): Path<String>,
    mut request: Request<axum::body::Body>,
    next: Next,
) -> Result<Response, ApiError> {
    let sql = AssertSqlSafe(format!(
        r#"
        SELECT id, name, enabled, read_only, allow_anonymous_access
        FROM "resources"
        WHERE (enabled = TRUE AND name = '{resource}')
        "#
    ));

    let row = sqlx::query_as::<_, ResourceRow>(sql)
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
