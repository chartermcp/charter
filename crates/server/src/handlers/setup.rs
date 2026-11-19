//! One-time `GET`/`POST /setup` for a cloud instance with no CLI.
//!
//! Mounted only when `charter serve` was given `CHARTER_SETUP_TOKEN`. A
//! successful submit creates the first operator and one API key, then burns
//! the secret.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::extract::{ConnectInfo, Form, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use kernel::db::auth::{ApiKeyRow, UserRow};
use kernel::db::{Database, DatabaseError, DatabaseExt, Transaction, TransactionExt};
use kernel::ledger::{Activity, Entity};
use kernel::validation::rules::{email as email_rule, required_str};
use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::services::auth::error::AuthError;
use crate::services::auth::throttle;
use crate::services::auth::tokens;
use crate::state::AppState;

/// Throttle scope for a wrong setup secret. Shared with the password auth
/// window: 5 failures per 15 minutes, per IP and globally.
const THROTTLE_SCOPE: &str = "setup_token";

const ADMIN_COUNT_SQL: &str =
    "SELECT to_jsonb(count(*)::bigint) FROM metadata_users WHERE admin_since IS NOT NULL";

const SHELL: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{{title}}</title>
<style>
  :root { color-scheme: dark; }
  body {
    margin: 0;
    min-height: 100vh;
    display: flex;
    align-items: center;
    justify-content: center;
    background: oklch(0.141 0.034 250);
    color: oklch(0.985 0.003 250);
    font-family: Geist, ui-sans-serif, system-ui, sans-serif;
    font-size: 0.875rem;
    line-height: 1.5rem;
  }
  main {
    width: min(24rem, calc(100% - 3rem));
    background: oklch(0.21 0.032 250);
    border: 1px solid oklch(0.274 0.028 250);
    border-radius: 8px;
    padding: 24px;
  }
  h1 { margin: 0 0 8px; font-size: 1rem; font-weight: 600; line-height: 1; }
  p { margin: 0 0 16px; color: oklch(0.705 0.014 250); }
  .error { color: oklch(0.8 0.12 18); }
  label {
    display: block;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    margin-bottom: 6px;
  }
  input {
    width: 100%;
    box-sizing: border-box;
    margin-bottom: 16px;
    height: 36px;
    padding: 0 12px;
    border-radius: 8px;
    border: 1px solid oklch(0.274 0.028 250);
    background: oklch(0.12 0.03 250);
    color: inherit;
    font: inherit;
  }
  button {
    height: 36px;
    padding: 0 16px;
    border: 0;
    border-radius: 8px;
    background: oklch(0.704 0.14 182.5);
    color: oklch(0.277 0.046 192.5);
    font: inherit;
    font-weight: 600;
  }
  code.key {
    display: block;
    margin: 0 0 16px;
    padding: 12px;
    border-radius: 8px;
    background: oklch(0.12 0.03 250);
    color: oklch(0.985 0.003 250);
    word-break: break-all;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  }
</style>
</head>
<body>
<main>
{{body}}
</main>
</body>
</html>
"#;

#[derive(Clone)]
struct SetupState {
    app: AppState,
    /// SHA-256 of `CHARTER_SETUP_TOKEN`, base64url without padding.
    token_hash: String,
}

#[derive(Deserialize)]
struct SetupForm {
    token: String,
    name: String,
    email: String,
}

#[derive(Deserialize)]
struct NonceRow {
    token_hash: String,
    consumed_at: Option<chrono::DateTime<chrono::Utc>>,
}

enum Outcome {
    Closed,
    Rejected,
    Invalid(&'static str),
    DuplicateEmail,
    Created {
        api_key: String,
        user: Box<UserRow>,
        key: Box<ApiKeyRow>,
    },
}

/// `GET`/`POST /setup`. `token_hash` is the hash of the configured secret.
pub fn router(state: AppState, token_hash: String) -> Router {
    Router::new()
        .route("/setup", get(show).post(submit))
        .with_state(SetupState {
            app: state,
            token_hash,
        })
}

/// Whether `/setup` should render a form: the secret is unburned and no
/// operator exists yet. Does not write.
pub(crate) async fn is_open(db: Arc<dyn Database>) -> Result<bool, DatabaseError> {
    Ok(matches!(gate(db.as_ref()).await?, Gate::Open))
}

enum Gate {
    Open,
    Closed,
}

async fn show(State(state): State<SetupState>) -> Response {
    // No row lock. The route stays mounted after the secret is used, and
    // waiters on that lock would hold every pooled connection.
    match gate(state.app.db().as_ref()).await {
        Ok(Gate::Open) => page(StatusCode::OK, form_page(None, "", "")),
        Ok(Gate::Closed) => not_found(),
        Err(err) => server_error(&err),
    }
}

async fn submit(
    State(state): State<SetupState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Form(form): Form<SetupForm>,
) -> Response {
    // A burned secret answers 404 before the attempt is counted, so it does
    // not look like a wrong secret.
    match gate(state.app.db().as_ref()).await {
        Ok(Gate::Closed) => return not_found(),
        Ok(Gate::Open) => {}
        Err(err) => return server_error(&err),
    }

    let ip = peer.ip().to_string();
    match locked_out(&state.app, &ip).await {
        Ok(Some(secs)) => {
            let message = format!("Too many attempts. Try again in {secs} seconds.");
            return page(
                StatusCode::TOO_MANY_REQUESTS,
                form_page(Some(&message), &form.name, &form.email),
            );
        }
        Ok(None) => {}
        Err(err) => return server_error(&err),
    }

    match prepare(&state, &form).await {
        Ok(Outcome::Created { api_key, user, key }) => {
            record_ledger(&state.app, &user, &key).await;
            tracing::info!(user_id = %user.id, "created the first operator from /setup");
            page(StatusCode::OK, success(&api_key))
        }
        Ok(Outcome::Rejected) => {
            note_failure(&state.app, &ip).await;
            page(
                StatusCode::BAD_REQUEST,
                form_page(
                    Some("That setup secret was not accepted."),
                    &form.name,
                    &form.email,
                ),
            )
        }
        Ok(Outcome::Invalid(message)) => page(
            StatusCode::BAD_REQUEST,
            form_page(Some(message), &form.name, &form.email),
        ),
        Ok(Outcome::DuplicateEmail) => page(
            StatusCode::BAD_REQUEST,
            form_page(
                Some("That email is already in use."),
                &form.name,
                &form.email,
            ),
        ),
        Ok(Outcome::Closed) => not_found(),
        Err(err) => server_error(&err),
    }
}

async fn prepare(state: &SetupState, form: &SetupForm) -> Result<Outcome, DatabaseError> {
    redeem(state.app.db(), &state.token_hash, form).await
}

async fn gate(db: &dyn Database) -> Result<Gate, DatabaseError> {
    if count_value(&db.execute(ADMIN_COUNT_SQL, &[]).await?) > 0 {
        return Ok(Gate::Closed);
    }
    let rows = db
        .query_as::<NonceRow>(
            "SELECT to_jsonb(n) FROM metadata_setup_nonce n WHERE n.id = true",
            &[],
        )
        .await?;
    match rows.into_iter().next() {
        Some(row) if row.consumed_at.is_some() => Ok(Gate::Closed),
        Some(_) | None => Ok(Gate::Open),
    }
}

async fn redeem(
    db: Arc<dyn Database>,
    configured_hash: &str,
    form: &SetupForm,
) -> Result<Outcome, DatabaseError> {
    let mut tx = db.begin().await?;
    // Two submits take this row lock in turn, so only one creates the operator.
    tx.execute(
        "INSERT INTO metadata_setup_nonce (id, token_hash)
         VALUES (true, $1)
         ON CONFLICT (id) DO NOTHING
         RETURNING to_jsonb(true)",
        &[json!(configured_hash)],
    )
    .await?;
    let Some(row) = lock_nonce(&mut *tx).await? else {
        return Err(DatabaseError::Internal(
            "setup nonce row missing after insert".to_owned(),
        ));
    };
    let admins = count_value(&tx.execute(ADMIN_COUNT_SQL, &[]).await?);
    if row.consumed_at.is_some() || admins > 0 {
        return Ok(Outcome::Closed);
    }
    if row.token_hash != configured_hash {
        tx.execute(
            "UPDATE metadata_setup_nonce SET token_hash = $1 WHERE id = true RETURNING to_jsonb(true)",
            &[json!(configured_hash)],
        )
        .await?;
    }

    let submitted = tokens::hash_api_key(&form.token);
    if !hashes_match(configured_hash, &submitted) {
        tx.commit().await?;
        return Ok(Outcome::Rejected);
    }

    let (name, email) = match normalized(form) {
        Ok(both) => both,
        Err(message) => {
            tx.commit().await?;
            return Ok(Outcome::Invalid(message));
        }
    };

    let user = match insert_operator(&mut *tx, &name, &email).await {
        Ok(user) => user,
        Err(DatabaseError::UniqueViolation { constraint, .. })
            if constraint.as_deref() == Some("metadata_idx_users_email") =>
        {
            return Ok(Outcome::DuplicateEmail);
        }
        Err(err) => return Err(err),
    };
    let api_key = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
    let key = insert_key(&mut *tx, user.id, &api_key).await?;
    let burned = tx
        .execute(
            "UPDATE metadata_setup_nonce
             SET consumed_at = now()
             WHERE id = true AND consumed_at IS NULL AND token_hash = $1
             RETURNING to_jsonb(true)",
            &[json!(configured_hash)],
        )
        .await?;
    if burned.is_empty() {
        return Ok(Outcome::Closed);
    }
    tx.commit().await?;
    Ok(Outcome::Created {
        api_key,
        user: Box::new(user),
        key: Box::new(key),
    })
}

async fn lock_nonce(tx: &mut dyn Transaction) -> Result<Option<NonceRow>, DatabaseError> {
    let rows = tx
        .query_as::<NonceRow>(
            "SELECT to_jsonb(n) FROM metadata_setup_nonce n WHERE n.id = true FOR UPDATE",
            &[],
        )
        .await?;
    Ok(rows.into_iter().next())
}

async fn insert_operator(
    tx: &mut dyn Transaction,
    name: &str,
    email: &str,
) -> Result<UserRow, DatabaseError> {
    // Two statements: an UPDATE in the same statement as the INSERT cannot see
    // the new row. `admin_since` is the row's own `created_at`.
    let rows = tx
        .query_as::<UserRow>(
            "WITH inserted AS (
                 INSERT INTO metadata_users (name, email, email_verified, role)
                 VALUES ($1, $2, true, 'admin')
                 RETURNING *
             )
             SELECT to_jsonb(inserted) FROM inserted",
            &[json!(name), json!(email)],
        )
        .await?;
    let Some(user) = rows.into_iter().next() else {
        return Err(DatabaseError::Internal(
            "INSERT ... RETURNING produced no operator".to_owned(),
        ));
    };
    let rows = tx
        .query_as::<UserRow>(
            "WITH updated AS (
                 UPDATE metadata_users
                 SET admin_since = created_at
                 WHERE id = $1::uuid
                 RETURNING *
             )
             SELECT to_jsonb(updated) FROM updated",
            &[json!(user.id)],
        )
        .await?;
    rows.into_iter().next().ok_or_else(|| {
        DatabaseError::Internal("setting admin_since produced no operator".to_owned())
    })
}

async fn insert_key(
    tx: &mut dyn Transaction,
    user_id: Uuid,
    plaintext: &str,
) -> Result<ApiKeyRow, DatabaseError> {
    let rows = tx
        .query_as::<ApiKeyRow>(
            "WITH inserted AS (
                 INSERT INTO metadata_api_keys (name, token_prefix, token_hash, user_id)
                 VALUES ($1, $2, $3, $4::uuid)
                 RETURNING *
             )
             SELECT to_jsonb(inserted) FROM inserted",
            &[
                json!("Setup key"),
                json!(tokens::key_prefix_hint(plaintext, 6)),
                json!(tokens::hash_api_key(plaintext)),
                json!(user_id),
            ],
        )
        .await?;
    rows.into_iter().next().ok_or_else(|| {
        DatabaseError::Internal("INSERT ... RETURNING produced no api key".to_owned())
    })
}

fn normalized(form: &SetupForm) -> Result<(String, String), &'static str> {
    let name = form.name.trim();
    if required_str(name).is_err() {
        return Err("Enter a name.");
    }
    let email = form.email.trim().to_lowercase();
    if email_rule(&email).is_err() {
        return Err("Enter a valid email address.");
    }
    Ok((name.to_owned(), email))
}

fn hashes_match(stored: &str, submitted: &str) -> bool {
    let left = stored.as_bytes();
    let right = submitted.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    left.ct_eq(right).into()
}

fn count_value(rows: &[Value]) -> i64 {
    rows.first().and_then(Value::as_i64).unwrap_or(0)
}

async fn locked_out(state: &AppState, ip: &str) -> Result<Option<u64>, DatabaseError> {
    let throttles = state.auth().token_throttles();
    let cutoff = throttle::window_cutoff(chrono::Utc::now());
    match throttle::check_and_throttle_both(&throttles, THROTTLE_SCOPE, ip, cutoff).await {
        Ok(()) => Ok(None),
        Err(AuthError::RateLimited { retry_after_secs }) => Ok(Some(retry_after_secs)),
        Err(err) => Err(DatabaseError::Internal(err.to_string())),
    }
}

async fn note_failure(state: &AppState, ip: &str) {
    let throttles = state.auth().token_throttles();
    let cutoff = throttle::window_cutoff(chrono::Utc::now());
    if let Err(err) = throttle::record_failure_both(&throttles, THROTTLE_SCOPE, ip, cutoff).await {
        tracing::error!(error = %err, "setup throttle record failed");
    }
}

async fn record_ledger(state: &AppState, user: &UserRow, key: &ApiKeyRow) {
    let activity = Activity::new(
        state.ledger(),
        Entity {
            kind: "setup".to_owned(),
            id: "setup".to_owned(),
            label: None,
        },
        "http",
    );
    let user_entity = Entity {
        kind: "user".to_owned(),
        id: user.id.to_string(),
        label: Some(user.email.clone()),
    };
    activity
        .record(
            "user.created",
            user_entity.clone(),
            json!({
                "after": {
                    "id": user.id,
                    "email": user.email,
                    "name": user.name,
                    "role": user.role,
                    "banned": user.banned,
                }
            }),
        )
        .await;
    activity
        .record(
            "admin.granted",
            user_entity,
            json!({
                "email": user.email,
                "adminSince": user.admin_since,
            }),
        )
        .await;
    activity
        .record(
            "api_key.created",
            Entity {
                kind: "api_key".to_owned(),
                id: key.id.to_string(),
                label: key.name.clone(),
            },
            json!({
                "after": {
                    "id": key.id,
                    "name": key.name,
                    "tokenPrefix": key.token_prefix,
                    "userId": key.user_id,
                }
            }),
        )
        .await;
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

fn server_error(err: &DatabaseError) -> Response {
    tracing::error!(error = %err, "setup failed");
    page(StatusCode::INTERNAL_SERVER_ERROR, failure_body())
}

fn page(status: StatusCode, body: String) -> Response {
    (
        status,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        body,
    )
        .into_response()
}

fn form_page(error: Option<&str>, name: &str, email: &str) -> String {
    let error_html = error.map_or_else(String::new, |message| {
        format!(r#"<p class="error">{}</p>"#, escape(message))
    });
    let body = format!(
        r#"<h1>Set up Charter</h1>
<p>Enter the setup secret, then the name and email for the first operator.</p>
{error_html}
<form method="post" action="/setup" autocomplete="off">
<label for="token">Setup secret</label>
<input id="token" name="token" type="password" autocomplete="off" required>
<label for="name">Name</label>
<input id="name" name="name" type="text" autocomplete="name" value="{name}" required>
<label for="email">Email</label>
<input id="email" name="email" type="email" autocomplete="email" value="{email}" required>
<button type="submit">Create operator</button>
</form>"#,
        name = escape(name),
        email = escape(email),
    );
    document("Set up Charter", &body)
}

fn success(api_key: &str) -> String {
    let body = format!(
        r#"<h1>Operator created</h1>
<p>Copy this API key now. Charter stores only a hash, so it cannot be shown again.</p>
<code class="key" id="api-key">{key}</code>
<p>Send it as <code>Authorization: Bearer</code> followed by the key. This operator has no password, so the console sign-in page will not accept the account.</p>
<p>This setup secret cannot be used again.</p>"#,
        key = escape(api_key),
    );
    document("Operator created", &body)
}

fn failure_body() -> String {
    document(
        "Setup failed",
        "<h1>Setup failed</h1><p>Charter could not finish setup. Try again.</p>",
    )
}

fn document(title: &str, body: &str) -> String {
    SHELL
        .replace("{{title}}", &escape(title))
        .replace("{{body}}", body)
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_encodes_markup() {
        assert_eq!(
            escape(r#"<a href="x">&'"#),
            "&lt;a href=&quot;x&quot;&gt;&amp;&#39;"
        );
    }

    #[test]
    fn equal_hashes_match_and_differing_hashes_do_not() {
        let hash = tokens::hash_api_key("0123456789abcdef0123456789abcdef");
        assert!(hashes_match(&hash, &hash));
        let other = tokens::hash_api_key("fedcba9876543210fedcba9876543210");
        assert!(!hashes_match(&hash, &other));
    }
}
