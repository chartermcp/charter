//! `DELETE /api/auth/me` — delete the signed-in account after re-checking the
//! current password. Cascades sessions, API keys, and credentials the same way
//! `charter users delete` does. A stolen session cookie alone is not enough.

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use kernel::validation::Document;
use serde_json::{Value, json};
use std::net::SocketAddr;

use crate::handlers::auth::client_ip;
use crate::handlers::auth::inputs::DeleteAccountRequest;
use crate::handlers::auth::principal::Principal;
use crate::http::{JsonApiRespond, Valid};
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::{password, throttle};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    principal: Principal,
    jar: SignedCookieJar,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Valid(body): Valid<DeleteAccountRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "delete_me", "auth", async {
        let auth = state.auth();
        let user = principal.user().clone();
        let user_id = user.id;

        let credential = auth
            .accounts()
            .find_credential(user_id)
            .await?
            .ok_or(AuthError::InvalidCredentials)?;
        let stored_hash = credential.password.as_deref().ok_or(AuthError::InvalidCredentials)?;

        // Same throttle shape as change-password: a stolen cookie must not get
        // unlimited attempts at the password that unlocks irreversible delete.
        let scope = format!("delete-account:{user_id}");
        let throttles = auth.token_throttles();
        let window_cutoff = throttle::window_cutoff(Utc::now());
        let ip = client_ip(&headers, Some(peer.ip()), &auth.config().trusted_proxies);

        throttle::check_and_throttle_both(&throttles, &scope, &ip, window_cutoff).await?;

        if !password::verify(&body.current_password, stored_hash)? {
            throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        }
        throttle::clear_both(&throttles, &scope, &ip).await;

        let deleted = auth.users().delete(user_id).await?;
        if !deleted {
            return Err(AuthError::Unauthenticated);
        }

        auth.cache.invalidate_by_user_id(user_id).await;

        database::ledger::Activity::new(
            state.ledger(),
            database::ledger::Entity {
                kind: if user.is_admin() {
                    "admin".to_owned()
                } else {
                    "user".to_owned()
                },
                id: user_id.to_string(),
                label: Some(user.name.clone()),
            },
            "http",
        )
        .record(
            "user.deleted",
            database::ledger::Entity {
                kind: "user".to_owned(),
                id: user_id.to_string(),
                label: Some(user.email.clone()),
            },
            json!({
                "before": {
                    "id": user.id,
                    "email": user.email,
                    "name": user.name,
                    "role": user.role,
                    "banned": user.banned,
                }
            }),
        )
        .await;

        let secure = auth.config().cookie_secure;
        let jar = cookies::clear_access(cookies::clear_session(jar, secure), secure);

        let doc: Document<Value> = Document::new(Value::Null).with_meta(json!({ "success": true }));
        Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
    })
    .await
}
