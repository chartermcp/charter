//! Control-plane HTTP routes, mounted at `/api/admin`.
//!
//! Kept apart from `/api/auth` so a route added to one can't pick up the
//! other's authentication by sitting next to it.

pub(crate) mod dev_token;
pub(crate) mod principal;
pub(crate) mod whoami;

use axum::Router;
use axum::routing::{get, post};

use crate::state::AppState;

/// Build the admin routes.
///
/// `dev-token` appears only when a dev issuer exists, which only `charter dev`
/// can produce — so a production server has no password login to attack.
pub(crate) fn router(state: &AppState) -> Router<AppState> {
    let router = Router::new().route("/whoami", get(whoami::handler));

    if state.admin_auth().dev_issuer().is_some() {
        tracing::warn!(
            "mounting POST /api/admin/dev-token: email/password login for the \
             control plane. This exists only under `charter dev`.",
        );
        return router.route("/dev-token", post(dev_token::handler));
    }

    router
}
