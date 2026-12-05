//! Buffer an Axum response into [`TestResponse`](kernel::testing::TestResponse).
//!
//! Unit tests call [`from_response`] on a handler or extractor response. They
//! do not boot the server or open Postgres.

use axum::body::to_bytes;
use axum::response::Response;

pub use kernel::testing::TestResponse;

/// The response body could not be buffered.
#[derive(Debug, thiserror::Error)]
#[error("failed to read the response body")]
pub struct ResponseBodyError(#[source] axum::Error);

/// Buffer `response` into a [`TestResponse`] without starting the server.
pub async fn from_response(response: Response) -> Result<TestResponse, ResponseBodyError> {
    let status = response.status().as_u16();
    let mut headers = Vec::new();
    for (name, value) in response.headers() {
        // Non-ASCII header bytes are not part of the JSON:API assertions.
        if let Ok(text) = value.to_str() {
            headers.push((name.as_str().to_owned(), text.to_owned()));
        }
    }

    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .map_err(ResponseBodyError)?;
    // A body that is not JSON is kept as a string so status assertions still run.
    let body = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };

    Ok(TestResponse::new(status, body).with_headers(headers))
}
