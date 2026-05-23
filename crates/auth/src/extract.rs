//! Custom request extractors that emit JSON-shaped errors so every response
//! under `/api/auth/*` keeps `Content-Type: application/json`.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use serde::de::DeserializeOwned;

use crate::error::AuthError;

/// Drop-in replacement for `axum::Json<T>` with JSON-shaped rejections.
///
/// Rejections round-trip through [`AuthError::InvalidJson`] — i.e. a malformed
/// body returns `400 BAD_REQUEST` with a JSON envelope instead of axum's
/// default `422 text/plain "Failed to deserialize the JSON body..."`.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonBody<T>(pub T);

impl<T, S> FromRequest<S> for JsonBody<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AuthError;

    async fn from_request(req: Request, state: &S) -> Result<Self, AuthError> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(AuthError::InvalidJson(rejection_message(&rejection))),
        }
    }
}

/// Pull a human-readable message off a `JsonRejection`. The default
/// `body_text` is fine on its own; we still wrap it here so future tweaks
/// (sanitizing column numbers, etc.) are one place.
fn rejection_message(rejection: &JsonRejection) -> String {
    rejection.body_text()
}
