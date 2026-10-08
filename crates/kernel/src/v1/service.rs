//! The `/v1` Tower service.

use std::convert::Infallible;
use std::task::{Context, Poll};

use bytes::Bytes;
use http::{Request, Response, StatusCode, header};
use http_body_util::Full;
use tower_service::Service;

use crate::Pool;
use crate::v1::execute::{self, ReadOutcome};
use crate::v1::future::ResponseFuture;
use crate::v1::parse::{self, ParseError};

/// Shared state for the `/v1` Tower service.
#[derive(Clone)]
pub struct Runtime {
    pool: Pool,
    /// 32-byte PASETO v4.local key for verifying access tokens.
    token_key: [u8; 32],
}

impl Runtime {
    /// Build a runtime over `pool` with the access-token signing key.
    #[must_use]
    pub const fn new(pool: Pool, token_key: [u8; 32]) -> Self {
        Self { pool, token_key }
    }

    /// The pool this runtime queries.
    #[must_use]
    pub const fn pool(&self) -> &Pool {
        &self.pool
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
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<B>) -> Self::Future {
        let pool = self.pool.clone();
        let token_key = self.token_key;
        let method = req.method().as_str().to_owned();
        let path = req.uri().path().to_owned();
        let query = req.uri().query().unwrap_or("").to_owned();
        let authorization = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned);
        ResponseFuture::from_future(async move {
            handle(
                &pool,
                &token_key,
                &method,
                &path,
                &query,
                authorization.as_deref(),
            )
            .await
        })
    }
}

async fn handle(
    pool: &Pool,
    token_key: &[u8; 32],
    method: &str,
    path: &str,
    query: &str,
    authorization: Option<&str>,
) -> Response<Full<Bytes>> {
    let binds = match parse::parse(method, path, query, authorization, token_key) {
        Ok(binds) => binds,
        Err(err) => return error_response(&err),
    };
    if method != "GET" && method != "HEAD" {
        return json_response(
            StatusCode::NOT_IMPLEMENTED,
            r#"{"errors":[{"status":"501","code":"not_implemented","title":"Not Implemented","detail":"only list and show run as one SQL statement"}]}"#,
        );
    }
    match execute::execute_read(pool, &binds).await {
        Ok(ReadOutcome::Ok(body)) => json_response(StatusCode::OK, &body.to_string()),
        Ok(ReadOutcome::NotFound) => json_response(
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"status":"404","code":"not_found","title":"Not Found","detail":"resource not found"}]}"#,
        ),
        Ok(ReadOutcome::Unauthenticated) => json_response(
            StatusCode::UNAUTHORIZED,
            r#"{"errors":[{"status":"401","code":"unauthenticated","title":"Unauthorized","detail":"api key rejected"}]}"#,
        ),
        Ok(ReadOutcome::Forbidden) => json_response(
            StatusCode::FORBIDDEN,
            r#"{"errors":[{"status":"403","code":"forbidden","title":"Forbidden","detail":"not allowed"}]}"#,
        ),
        Err(err) => {
            tracing::error!(error = %err, "v1 read failed");
            json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                r#"{"errors":[{"status":"500","code":"internal_error","title":"Internal Server Error","detail":"query failed"}]}"#,
            )
        }
    }
}

fn error_response(err: &ParseError) -> Response<Full<Bytes>> {
    match err {
        ParseError::Unauthorized => json_response(
            StatusCode::UNAUTHORIZED,
            r#"{"errors":[{"status":"401","code":"unauthenticated","title":"Unauthorized","detail":"bearer token required"}]}"#,
        ),
        ParseError::InvalidAccessToken => json_response(
            StatusCode::UNAUTHORIZED,
            r#"{"errors":[{"status":"401","code":"unauthenticated","title":"Unauthorized","detail":"access token rejected"}]}"#,
        ),
        ParseError::BadPath => json_response(
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"status":"404","code":"not_found","title":"Not Found","detail":"path not recognized"}]}"#,
        ),
        ParseError::BadMethod => json_response(
            StatusCode::METHOD_NOT_ALLOWED,
            r#"{"errors":[{"status":"405","code":"method_not_allowed","title":"Method Not Allowed","detail":"method not allowed"}]}"#,
        ),
        ParseError::BadQuery(name) => json_response(
            StatusCode::BAD_REQUEST,
            &format!(
                r#"{{"errors":[{{"status":"400","code":"invalid_query","title":"Bad Request","detail":"invalid {name}"}}]}}"#
            ),
        ),
    }
}

fn json_response(status: StatusCode, body: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/vnd.api+json")
        .body(Full::new(Bytes::from(body.to_owned())))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from_static(b"error"))))
}

#[cfg(test)]
mod tests {
    use http::Request;
    use tower::ServiceExt;

    use super::Runtime;
    use crate::access_token::derive_token_key;

    fn runtime() -> Runtime {
        let pg = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://u:p@127.0.0.1:1/never")
            .expect("connect_lazy never performs I/O");
        Runtime::new(
            crate::Pool::Postgres(pg),
            derive_token_key(b"test-runtime-key"),
        )
    }

    #[tokio::test]
    async fn missing_credentials_are_unauthorized() {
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
        assert_eq!(response.status(), http::StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn bad_query_is_a_client_error() {
        let response = runtime()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/widgets?_limit=0")
                    .header(http::header::AUTHORIZATION, "Bearer token")
                    .body(())
                    .expect("build request"),
            )
            .await
            .expect("service is infallible");
        assert_eq!(response.status(), http::StatusCode::BAD_REQUEST);
    }
}
