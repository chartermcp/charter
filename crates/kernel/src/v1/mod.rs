//! Records bounded context: schema interpreter for `/v1` CRUD, query parsing,
//! and lifecycle events. HTTP handlers live in `server::handlers::records`.
//!
//! The one-SQL [`Runtime`] remains a parallel bearer list/show path.

mod actor;
mod context;
mod execute;
mod future;
mod hooks;
mod import_batch;
mod include_query;
mod lifecycle;
pub mod list_query;
mod parse;
pub mod resource;
mod service;
mod sql;

pub use actor::{Actor, RequestActor};
pub use context::{Action, ResourceContext, RowScope, action_from_method};
pub use future::ResponseFuture;
pub use hooks::WebhookDispatch;
pub use import_batch::{ImportBatchJob, MAX_IMPORT_ROWS, ROWS_PER_JOB};
pub use lifecycle::{LifecycleEvent, RecordVerb};
pub use list_query::{ListOptions, parse};
pub use parse::{Binds, Credential, ParseError};
pub use resource::{
    DbFilterOutcome, ImportDispatch, ListResult, MutationResult, ResourceService, ServiceError,
    ShowResult, WriteEnvelope, db_failure, filters_to_db, pick_permission, project_fields,
    row_error_limit,
};
pub use service::Runtime;
pub use sql::LIST_SQL_SKETCH;
