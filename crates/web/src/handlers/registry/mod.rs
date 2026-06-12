//! Static registry handlers under `/v1/metadata`: `resources` and
//! `permissions`. Thin adapters over the registry services.
//!
//! Filled in by Phase 2 Track B (ported from `metadata/src/{resources,permissions}.rs`).

pub(crate) mod permissions;
pub(crate) mod resources;
