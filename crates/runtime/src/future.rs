//! Named response future for [`crate::Runtime`].
//!
//! Tower services return a concrete [`Future`] from [`Service::call`] rather
//! than an opaque `async` block so callers (and later layers) can name the
//! type. When the one-SQL path lands, this future will drive the query; today
//! it completes immediately with the scaffold `501`.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use http::Response;
use http_body_util::Full;

/// Future produced by [`crate::Runtime::call`](tower_service::Service::call).
pub struct ResponseFuture {
    response: Option<Response<Full<Bytes>>>,
}

impl ResponseFuture {
    /// Complete immediately with `response`.
    pub(crate) const fn ready(response: Response<Full<Bytes>>) -> Self {
        Self {
            response: Some(response),
        }
    }
}

impl Future for ResponseFuture {
    type Output = Result<Response<Full<Bytes>>, Infallible>;

    fn poll(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        let response = self
            .response
            .take()
            .unwrap_or_else(crate::service::fallback_response);
        Poll::Ready(Ok(response))
    }
}
