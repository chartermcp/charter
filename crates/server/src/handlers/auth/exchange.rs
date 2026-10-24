//! `POST /api/auth/exchange` — exchange an opaque `crt_` API key for a fresh
//! PASETO access token.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use chrono::Utc;
use kernel::validation::Document;
use serde_json::{Value, json};

use crate::http::JsonApiRespond;
use crate::http::bearer_token;
use crate::services::auth::access_token;
use crate::services::auth::access_token::mint_api_key_access;
use crate::services::auth::error::AuthError;
use crate::services::auth::tokens;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "exchange", "auth", async {
        let auth = state.auth();
        let plaintext = bearer_token::parse(&headers).ok_or(AuthError::Unauthenticated)?;

        if access_token::looks_like_access_token(&plaintext) {
            return Err(AuthError::BadRequest(
                "exchange expects an opaque API key, not an access token".to_owned(),
            ));
        }

        let hashed = tokens::hash_api_key(&plaintext);
        let Some(row) = auth.api_keys().find_by_hash(&hashed).await? else {
            return Err(AuthError::InvalidCredentials);
        };

        if let Some(expires_at) = row.expires_at
            && expires_at <= Utc::now()
        {
            return Err(AuthError::SessionExpired);
        }

        let user = auth
            .users()
            .get(row.user_id)
            .await?
            .ok_or(AuthError::InvalidCredentials)?;

        if user.is_actively_banned() {
            auth.cache.invalidate_by_user_id(user.id).await;
            return Err(AuthError::Forbidden);
        }

        let (access, expires_at) = mint_api_key_access(auth, &user, row.id)?;

        drop(auth.api_keys().touch(row.id).await);

        let doc: Document<Value> = Document::new(Value::Null).with_meta(json!({
            "accessToken": access,
            "tokenType": "Bearer",
            "expiresAt": expires_at,
        }));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}
