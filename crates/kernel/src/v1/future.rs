//! Named response future for [`crate::v1::Runtime`].

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use http::Response;
use http_body_util::Full;

type BoxedResponse =
    Pin<Box<dyn Future<Output = Result<Response<Full<Bytes>>, Infallible>> + Send>>;

/// Future produced by [`crate::v1::Runtime`](tower_service::Service::call).
pub struct ResponseFuture {
    inner: BoxedResponse,
}

impl ResponseFuture {
    /// Drive `future` to a response.
    pub(crate) fn from_future<F>(future: F) -> Self
    where
        F: Future<Output = Response<Full<Bytes>>> + Send + 'static,
    {
        Self {
            inner: Box::pin(async move { Ok(future.await) }),
        }
    }
}

impl Future for ResponseFuture {
    type Output = Result<Response<Full<Bytes>>, Infallible>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.get_mut().inner.as_mut().poll(cx)
    }
}
