//! The `/v1` Tower service.
//!
//! Shape follows the usual Tower leaf-service pattern (clone-and-replace in
//! [`Service::call`], named [`ResponseFuture`], always-ready [`poll_ready`]).
//! See the crate README for how that maps onto Charter's one-SQL design.

use std::convert::Infallible;
use std::task::{Context, Poll};

use bytes::Bytes;
use http::{Request, Response, StatusCode, header};
use http_body_util::Full;
use kernel::Pool;
use tower_service::Service;

use crate::future::ResponseFuture;

/// Shared state for the `/v1` Tower service.
///
/// Holds the pool the eventual single SQL statement will run on. Cheap to
/// clone (each backend pool is an `Arc` under the hood) — Tower expects
/// services to be [`Clone`] so each in-flight request can own its own handle.
#[derive(Clone)]
pub struct Runtime {
    pool: Pool,
}

impl Runtime {
    /// Build a runtime over `pool`. Does not open connections by itself.
    #[must_use]
    pub const fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// The pool this runtime will query.
    #[must_use]
    pub const fn pool(&self) -> &Pool {
        &self.pool
    }

    /// Handle one request. Tomorrow: parse → bind → one SQL → JSON:API.
    /// Today: scaffold `501`.
    fn handle<B>(&self, _req: Request<B>) -> Response<Full<Bytes>> {
        let _ = &self.pool;
        not_implemented()
    }
}

impl<B> Service<Request<B>> for Runtime
where
    B: Send + 'static,
{
    type Response = Response<Full<Bytes>>;
    type Error = Infallible;
    type Future = ResponseFuture;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // Leaf service: no buffering / concurrency limit yet. When the pool
        // (or a tower `Buffer`/`ConcurrencyLimit` layer) participates, readiness
        // propagates through here.
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<B>) -> Self::Future {
        // Clone-and-replace: the future takes the instance that was just marked
        // ready; `self` keeps a fresh clone for the next `poll_ready` / `call`.
        // Same idiom as Tower's own middleware and the fettblog intro slides.
        let mut ready = self.clone();
        std::mem::swap(self, &mut ready);
        ResponseFuture::ready(ready.handle(req))
    }
}

fn not_implemented() -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::NOT_IMPLEMENTED)
        .header(header::CONTENT_TYPE, "application/vnd.api+json")
        .body(Full::new(Bytes::from_static(
            br#"{"errors":[{"status":"501","code":"not_implemented","title":"Not Implemented","detail":"runtime /v1 scaffold; live traffic still uses server handlers"}]}"#,
        )))
        .unwrap_or_else(|_| fallback_response())
}

/// Last-resort body if the JSON:API builder somehow fails.
pub(crate) fn fallback_response() -> Response<Full<Bytes>> {
    Response::new(Full::new(Bytes::from_static(b"not implemented")))
}

#[cfg(test)]
mod tests {
    use http::Request;
    use tower::ServiceExt;
    use tower_service::Service;

    use super::Runtime;

    fn runtime() -> Runtime {
        let pg = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://u:p@127.0.0.1:1/never")
            .expect("connect_lazy never performs I/O");
        Runtime::new(kernel::Pool::Postgres(pg))
    }

    #[tokio::test]
    async fn stub_answers_501_for_any_request() {
        let response = runtime()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/widgets")
                    .body(())
                    .expect("build request"),
            )
            .await
            .expect("service is infallible");

        assert_eq!(response.status(), http::StatusCode::NOT_IMPLEMENTED);
        assert_eq!(
            response
                .headers()
                .get(http::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/vnd.api+json")
        );
    }

    #[tokio::test]
    async fn clone_and_replace_leaves_the_service_ready_for_a_second_call() {
        let mut svc = runtime();
        let first = Service::call(
            &mut svc,
            Request::builder()
                .uri("/v1/a")
                .body(())
                .expect("build request"),
        );
        let second = Service::call(
            &mut svc,
            Request::builder()
                .uri("/v1/b")
                .body(())
                .expect("build request"),
        );
        assert_eq!(
            first.await.expect("ok").status(),
            http::StatusCode::NOT_IMPLEMENTED
        );
        assert_eq!(
            second.await.expect("ok").status(),
            http::StatusCode::NOT_IMPLEMENTED
        );
    }
}
