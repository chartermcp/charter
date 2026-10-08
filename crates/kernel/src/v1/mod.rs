//! Full-parity `/v1` records plane: resource CRUD, query parsing, and HTTP
//! handlers. The one-SQL [`Runtime`] remains a parallel bearer list/show path.
//!
//! Live traffic nests the axum records router from [`records_router`] via
//! [`crate::v1::handlers`].

mod actor;
mod context;
mod execute;
mod future;
mod handlers;
mod hooks;
mod import_batch;
mod include_query;
mod list_query;
mod parse;
pub mod resource;
mod service;
mod sql;

pub use actor::{Actor, RequestActor};
pub use context::{Action, ResourceContext, RowScope, action_from_method};
pub use future::ResponseFuture;
pub use handlers::{RecordsState, records_router};
pub use hooks::WebhookDispatch;
pub use import_batch::{ImportBatchJob, MAX_IMPORT_ROWS, ROWS_PER_JOB};
pub use list_query::ListOptions;
pub use parse::{Binds, Credential, ParseError};
pub use resource::{
    DbFilterOutcome, ImportDispatch, ListResult, MutationResult, ResourceService, ServiceError,
    ShowResult, WriteEnvelope, db_failure, filters_to_db, pick_permission, project_fields,
    row_error_limit,
};
pub use service::Runtime;
pub use sql::LIST_SQL_SKETCH;
