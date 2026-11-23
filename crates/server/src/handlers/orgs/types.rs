use kernel::db::{Members, OrgRole};
use uuid::Uuid;

use super::error::OrgError;
use crate::handlers::auth::principal::Principal;
use crate::state::AppState;

pub(crate) fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "org".to_owned()
    } else {
        out
    }
}

pub(crate) fn forbidden(detail: &str) -> axum::response::Response {
    OrgError::Forbidden(detail.to_owned()).into_response()
}

pub(crate) fn not_found(what: &str) -> axum::response::Response {
    OrgError::NotFound(what.to_owned()).into_response()
}

pub(crate) fn server_error(err: kernel::db::Error) -> axum::response::Response {
    OrgError::Database(err).into_response()
}

pub(crate) fn internal_error(err: impl std::fmt::Display) -> axum::response::Response {
    OrgError::Internal(err.to_string()).into_response()
}

pub(crate) fn bad_request(detail: &str) -> axum::response::Response {
    OrgError::BadRequest(detail.to_owned()).into_response()
}

/// Operators always pass. Otherwise the caller must be a member; when
/// `manage` is true they must be owner or admin.
pub(crate) async fn require_org_manager(
    state: &AppState,
    principal: &Principal,
    org_id: Uuid,
    manage: bool,
) -> Result<Option<OrgRole>, Box<axum::response::Response>> {
    if principal.user().is_admin() {
        return Ok(None);
    }
    let member = Members::new(state.db())
        .get(org_id, principal.user().id)
        .await
        .map_err(|err| Box::new(server_error(err)))?;
    let Some(member) = member else {
        return Err(Box::new(forbidden("not a member of this organization")));
    };
    let role = member
        .role()
        .ok_or_else(|| Box::new(forbidden("invalid org role")))?;
    if manage && !role.can_manage() {
        return Err(Box::new(forbidden("org owner or admin required")));
    }
    Ok(Some(role))
}

pub(crate) fn hash_token(token: &str) -> String {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(token.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub(crate) fn new_invite_token() -> String {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use rand::Rng;
    let mut buf = [0u8; 32];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

use axum::response::IntoResponse;
