//! Static registry handlers under `/v1/metadata`: `resources`, `permissions`,
//! and `fields`. Thin adapters over the registry services.

pub(crate) mod fields;
pub(crate) mod permissions;
pub(crate) mod resources;
pub(crate) mod webhooks;
