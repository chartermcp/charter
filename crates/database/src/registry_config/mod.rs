//! Charter registry config: parse the TOML registry format, store it in
//! `resources` / `fields` / `permissions` / `webhooks`, and reconstruct it
//! back out.
//!
//! Schema/DDL lives in the `db` crate (`crate::db::migrate`); this crate is purely
//! the config ↔ database transport layer.

mod load;

mod convert;
mod diff;
mod export;
mod pool_sql;
mod references;
mod store;
mod sync;
mod telemetry;
pub mod types;
mod validate;
#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub use self::types::*;
pub use diff::{
    BindingEntry, Change, Counts, Diff, Entry, ImportReport, OutcomeCounts, PermissionEntry, PruneReport,
    ReconcileReport, configs_equivalent, diff,
};
pub use references::{UndeclaredReferences, check_resource_references};
pub use store::Store;
pub use validate::validate_config_shapes;

#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub use load::*;
