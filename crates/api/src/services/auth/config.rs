//! Auth configuration.
//!
//! The canonical `AuthConfig` moved to the `server` crate (US-003, D2). This
//! module now re-exports it so every existing `crate::services::auth::config::
//! AuthConfig` path — and the public `api::AuthConfig` facade — resolves to the
//! single definition in `server`.

pub(crate) use server::AuthConfig;
