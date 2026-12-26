//! Load an existing session on public docs without creating one for anonymous visitors.

use laravel::http::{Middleware, Next, Request, Response};
use laravel::session::StartSession;

/// Starts the session only when the request already carries a session cookie.
///
/// Public `GET /docs` stays cookieless. After SSO login the browser sends the session cookie, so
/// docs can render a CSRF token for `POST /api/auth/token/session`.
pub struct ResumeExistingSession;

impl Middleware for ResumeExistingSession {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        if request.cookie(&laravel::config().session.cookie).is_none() {
            return Ok(next.run(request).await);
        }

        StartSession.handle(request, next).await
    }
}
