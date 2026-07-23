//! HTTP handlers. Thin adapters: extract, call a service, format the response.
//!
//!   - [`resources`] — the dynamic `/v1/{resource}` data plane (Track A)
//!   - [`registry`]  — the static `/v1/metadata/{resources,permissions}` plane (Track B)
//!   - [`install`]   — `POST /v1/metadata/setup` (Track C)
//!   - [`health`]   — operational endpoints (Track A). The `OpenAPI` document
//!     endpoints live in the `server` crate (`server::openapi_router`).

pub(crate) mod auth;
pub(crate) mod health;
pub(crate) mod install;
pub(crate) mod registry;
pub(crate) mod resources;
