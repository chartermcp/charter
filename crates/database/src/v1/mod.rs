//! Records bounded context: schema interpreter for `/v1` CRUD, query parsing,
//! and lifecycle events. HTTP handlers live in `charter_http::handlers::records`.
//!
//! The live product path is [`ResourceService`].

mod actor;
pub mod application;
mod attr_filter;
mod authorize;
mod context;
mod hooks;
mod import_batch;
mod include_query;
mod lifecycle;
pub mod list_query;
pub mod resource;

pub use actor::{Actor, RequestActor, current_actor, scope_actor};
pub use application::{
    actor_ref, create_record, delete_record, get_record, list_records, replace_record, update_record,
};
pub use attr_filter::attributes_match_filters;
pub use authorize::{AuthorizeError, auth_users_self_read_context, authorize_for_actor};
pub use context::{Action, ResourceContext, RowScope};
pub use hooks::{LifecycleBroadcast, LifecycleNotice, NoopLifecycleBroadcast, NoopWebhookDispatch, WebhookDispatch};
pub use import_batch::{ImportBatchJob, MAX_IMPORT_ROWS, ROWS_PER_JOB};
pub use lifecycle::{LifecycleEvent, RecordVerb};
pub use list_query::{ListOptions, parse};
pub use resource::{
    DbFilterOutcome, ImportDispatch, ListResult, MutationResult, ResourceService, ServiceError, ShowResult,
    WriteEnvelope, db_failure, filters_to_db, pick_permission, project_fields, row_error_limit,
};
