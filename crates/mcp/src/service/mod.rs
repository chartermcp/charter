//! The MCP tool surface over the [`database::db::Database`] port and the [`registry`]
//! validate-then-persist layer: `get_record`/`list_records` wrap the port
//! (gated on the addressed resource existing and being enabled, and on the
//! configured [`DatabaseService::mcp_role`]'s read permission — see
//! [`database::registry::authz`]), the schema-mutation tools wrap
//! `database::registry::{Resources, Fields, ResourceFields, Permissions}`.
//!
//! Filter, sort, and paging semantics must stay in sync with the HTTP query
//! grammar in `crates/http/src/http/list_query.rs`. Authorization semantics
//! (permission lookup, field projection, row filters) must stay in sync with
//! the HTTP data plane in `crates/http/src/services/resource/mod.rs`, both
//! built on the shared [`database::registry::authz`].

mod database_service;

pub(crate) mod dto;
pub(crate) mod errors;
pub(crate) mod query;
pub use dto::{
    AttachFieldParams, CreateFieldParams, CreateResourceParams, CreateWebhookParams, DeleteFieldParams,
    DeletePermissionParams, DeleteResourceParams, DeleteResult, DeleteWebhookParams, DetachFieldParams, FieldOut,
    FilterOp, FilterParam, GetRecordParams, GetRecordResult, GetUserParams, GetUserResult, GetWebhookParams,
    GetWebhookResult, GrantPermissionParams, ListRecordsParams, ListRecordsResult, ListResourceFieldsParams,
    ListResourceFieldsResult, ListUsersParams, ListUsersResult, ListWebhooksResult, PermissionOut, RecordOut,
    RelationParam, ResourceFieldOut, ResourceOut, SortDirection, SortParam, UpdateFieldParams, UpdateFieldResult,
    UpdatePermissionParams, UpdatePermissionResult, UpdateResourceFieldParams, UpdateResourceFieldResult,
    UpdateResourceParams, UpdateResourceResult, UserOut, ValueKind, WebhookOut,
};

#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub use database_service::*;
