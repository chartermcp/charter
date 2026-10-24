//! Password sign-in use case (session minting).
//!
//! HTTP mapping lives in `handlers::auth::sign_in`; this module owns the
//! credential check and session cookie construction.

use axum::http::HeaderMap;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use kernel::db::auth::CreateSession;
use serde_json::json;
use std::net::IpAddr;

use crate::handlers::auth::{client_ip, session_duration};
use crate::services::auth::access_token::mint_session_access;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::{password, throttle, tokens};
use crate::state::AppState;

/// A session cookie plus the user it belongs to.
pub(crate) struct EstablishedSession {
    pub jar: SignedCookieJar,
    pub user: kernel::db::auth::UserRow,
    pub session: kernel::db::auth::SessionRow,
    pub access_token: String,
}

/// The password attempt [`establish`] checks.
pub(crate) struct PasswordSignIn<'a> {
    pub headers: &'a HeaderMap,
    pub peer: Option<IpAddr>,
    pub email: &'a str,
    pub password: &'a str,
    pub remember_me: Option<bool>,
}

/// Check the password and mint a session cookie. `remember_me: Some(false)`
/// is a 24-hour session; anything else uses the configured TTL.
pub(crate) async fn establish(
    state: &AppState,
    jar: SignedCookieJar,
    attempt: PasswordSignIn<'_>,
) -> Result<EstablishedSession, AuthError> {
    let auth = state.auth();
    let config = auth.config();

    if !config.email_password_enabled {
        return Err(AuthError::Forbidden);
    }

    let PasswordSignIn {
        headers,
        peer,
        email,
        password,
        remember_me,
    } = attempt;
    let email = email.trim().to_lowercase();
    let scope = format!("sign-in:{email}");
    let throttles = auth.token_throttles();
    let window_cutoff = throttle::window_cutoff(Utc::now());
    let ip = client_ip(headers, peer, &config.trusted_proxies);

    // Pre-check throttle so an attacker can't burn argon2 cycles trying.
    throttle::check_and_throttle_both(&throttles, &scope, &ip, window_cutoff).await?;

    let Some(user) = auth.users().find_by_email(&email).await? else {
        throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
        password::verify_dummy(password);
        return Err(AuthError::InvalidCredentials);
    };

    if config.require_email_verification && !user.email_verified {
        throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
        return Err(AuthError::InvalidCredentials);
    }

    let Some(credential) = auth.accounts().find_credential(user.id).await? else {
        throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
        password::verify_dummy(password);
        return Err(AuthError::InvalidCredentials);
    };
    let Some(stored_hash) = credential.password.as_deref() else {
        throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
        password::verify_dummy(password);
        return Err(AuthError::InvalidCredentials);
    };

    if !password::verify(password, stored_hash)? {
        throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
        return Err(AuthError::InvalidCredentials);
    }

    // After a correct password so this 403 doesn't enumerate banned
    // addresses the way a pre-hash check would.
    if user.is_actively_banned() {
        auth.cache.invalidate_by_user_id(user.id).await;
        return Err(AuthError::Forbidden);
    }

    // Success: clear both counters (best-effort) before minting a session.
    throttle::clear_both(&throttles, &scope, &ip).await;

    let token = tokens::random_session_token();
    let ttl = if matches!(remember_me, Some(false)) {
        chrono::Duration::hours(24)
    } else {
        session_duration(config.session_ttl)
    };
    let expires_at = Utc::now() + ttl;

    let session = auth
        .sessions()
        .create(CreateSession {
            user_id: user.id,
            token: token.clone(),
            expires_at,
            ip_address: None,
            user_agent: None,
        })
        .await?;
    kernel::ledger::Activity::new(
        state.ledger(),
        kernel::ledger::Entity {
            kind: "user".to_owned(),
            id: user.id.to_string(),
            label: Some(user.email.clone()),
        },
        "http",
    )
    .record(
        "session.created",
        kernel::ledger::Entity {
            kind: "session".to_owned(),
            id: session.id.to_string(),
            label: None,
        },
        json!({ "userId": user.id }),
    )
    .await;

    let jar = cookies::set_session(jar, token, expires_at, config.cookie_secure);
    let (access_token, access_expires) = mint_session_access(auth, &user, &session)?;
    let jar = cookies::set_access(
        jar,
        access_token.clone(),
        access_expires,
        config.cookie_secure,
    );

    Ok(EstablishedSession {
        jar,
        user,
        session,
        access_token,
    })
}
