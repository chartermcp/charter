//! `ResourceService` — serves `/v1/{resource}` for every resource the registry
//! defines. The work is split across this module and [`filters`], [`validate`],
//! [`csv_staging`], and [`sideload`].

mod resource_service;

mod checks;
mod csv_staging;
mod filters;
mod relations;
mod sideload;
mod validate;
pub use csv_staging::row_error_limit;
pub use filters::{DbFilterOutcome, filters_to_db, pick_permission, project_fields};

#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub use resource_service::*;
