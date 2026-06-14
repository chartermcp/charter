//! `AuthService::get_session` + `sign_out` — session read/teardown logic.

use chrono::Utc;
use db::auth::{SessionRow, UserRow};

use crate::error::ApiError;
use crate::services::auth::AuthService;

/// An active, non-expired session and its user. `None` means anonymous or
/// expired (the latter is purged as a side effect).
pub(crate) struct SessionView {
    pub(crate) session: SessionRow,
    pub(crate) user: UserRow,
}

#[allow(clippy::multiple_inherent_impl)] // AuthService is intentionally split per-endpoint across files (mirrors the webhook fold).
impl AuthService {
    /// Resolve the session named by `token`. Returns `None` for a missing,
    /// expired (purged here), or orphaned session — the handler renders all of
    /// these as `{ "data": null }`.
    pub(crate) async fn get_session(
        &self,
        token: &str,
    ) -> Result<Option<SessionView>, ApiError> {
        let state = &self.auth;

        let Some(session) = state.sessions().find_by_token(token).await? else {
            return Ok(None);
        };

        if session.expires_at <= Utc::now() {
            // Best-effort cleanup; don't fail the request on a delete error.
            drop(state.sessions().delete(session.id).await);
            return Ok(None);
        }

        let Some(user) = state.users().get(session.user_id).await? else {
            return Ok(None);
        };

        Ok(Some(SessionView { session, user }))
    }

    /// Delete the session named by `token` (if any). Idempotent — a request
    /// without a session is a no-op.
    pub(crate) async fn sign_out(&self, token: &str) -> Result<(), ApiError> {
        self.auth.sessions().delete_by_token(token).await?;
        Ok(())
    }
}
