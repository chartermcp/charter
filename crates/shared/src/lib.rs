//! Primitives shared across the workspace crates.
//!
//! Everything here is pure HTTP/domain logic with no dependency on the storage,
//! server, or telemetry stacks (no sqlx, axum server, reqwest, moka, or otel).
//! The crates that need it (`db`, `auth`, …) all depend on this one so the logic
//! lives in exactly one place.

pub mod headers;
pub mod query;
pub mod tokens;
