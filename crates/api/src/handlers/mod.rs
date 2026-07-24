//! HTTP handlers. Thin adapters: extract, call a service, format the response.
//!
//!   - [`resources`] — the dynamic `/v1/{resource}` data plane (Track A)
//!   - [`install`]   — `POST /v1/metadata/setup` (Track C)
//!   - [`health`]   — operational endpoints (Track A). The `OpenAPI` document
//!     endpoints and the `/v1/metadata` registry CRUD both live in the `server`
//!     crate (`server::openapi_router`, `server::metadata_router`).

pub(crate) mod auth;
pub(crate) mod health;
pub(crate) mod install;
pub(crate) mod resources;
