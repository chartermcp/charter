//! Control-plane HTTP routes, mounted at `/api/admin` behind
//! [`require_admin`](crate::middleware::require_admin::require_admin).
//!
//! Kept apart from `/api/auth` so a route added to one can't pick up the
//! other's authentication by sitting next to it.

pub(crate) mod whoami;

use axum::Router;
use axum::routing::get;

use crate::state::AppState;

/// Build the admin routes. The caller supplies the gate.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route("/whoami", get(whoami::handler))
}
