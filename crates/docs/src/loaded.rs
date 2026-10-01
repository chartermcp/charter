//! One registry load per request, shared by the layout and the page.

use topcoat::context::{app_context, memoize};

use crate::error::DocsError;
use crate::load::{self, Loaded};
use crate::state::DocsState;

/// Load the live spec once for this request.
///
/// `as_ref` hands callers a borrow of the cached value, so the layout and the
/// page do not each rebuild the `OpenAPI` document.
#[memoize(as_ref)]
pub(crate) async fn request_loaded(cx: &topcoat::context::Cx) -> Result<Loaded, DocsError> {
    let state: &DocsState = app_context(cx);
    load::load(&state.db).await
}
