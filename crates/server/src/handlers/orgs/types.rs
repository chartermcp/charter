use axum::http::StatusCode;
use kernel::db::{Members, OrgRole};
use kernel::validation::{ErrorDocument, codes};
use uuid::Uuid;

use crate::handlers::auth::principal::Principal;
use crate::http::JsonApiRespond;
use crate::state::AppState;

// JsonApiRespond provides into_response_with used below.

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
    ErrorDocument::single(
        StatusCode::FORBIDDEN.as_u16(),
        codes::FORBIDDEN,
        "Forbidden",
        detail,
    )
    .into_response_with(StatusCode::FORBIDDEN)
}

pub(crate) fn not_found(what: &str) -> axum::response::Response {
    ErrorDocument::single(
        StatusCode::NOT_FOUND.as_u16(),
        codes::NOT_FOUND,
        "Not Found",
        format!("{what} not found"),
    )
    .into_response_with(StatusCode::NOT_FOUND)
}

pub(crate) fn server_error(err: &impl std::fmt::Display) -> axum::response::Response {
    tracing::error!(error = %err, "orgs handler error");
    ErrorDocument::single(
        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
        codes::INTERNAL_ERROR,
        "Internal Server Error",
        "internal error",
    )
    .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
}

pub(crate) fn bad_request(detail: &str) -> axum::response::Response {
    ErrorDocument::single(
        StatusCode::BAD_REQUEST.as_u16(),
        codes::VALIDATION_ERROR,
        "Validation Error",
        detail,
    )
    .into_response_with(StatusCode::BAD_REQUEST)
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
        .map_err(|err| Box::new(server_error(&err)))?;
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
