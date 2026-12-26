mod authentication;
mod authorization;
mod console_admin;
mod handle_inertia_requests;
mod resume_existing_session;

use laravel::http::{Next, middleware};
use laravel::prelude::*;

pub use authentication::{authenticate_token, unauthenticated};
pub use authorization::authorize_resource;
pub use console_admin::require_console_admin;
pub use handle_inertia_requests::HandleInertiaRequests;
pub use resume_existing_session::ResumeExistingSession;

#[middleware]
pub async fn example_middleware(request: Request, next: Next) -> Response {
    next.run(request).await
}
