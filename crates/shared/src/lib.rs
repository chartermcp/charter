//! Wasm-safe primitives shared by the native server and the Cloudflare Worker.
//!
//! Everything here is pure HTTP/domain logic with **no** dependency on packages
//! that fail to compile for `wasm32-unknown-unknown` (no sqlx, tokio-net, axum
//! server, reqwest, moka, or otel). The native crates (`db`, `auth`, …) and the
//! worker both depend on this crate so the logic lives in exactly one place.

pub mod headers;
pub mod query;
pub mod tokens;
