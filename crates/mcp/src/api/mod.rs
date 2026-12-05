//! End-user Resource MCP: record CRUD under a real API principal.
//!
//! Distinct from the admin [`super::service::DatabaseService`] surface: no
//! schema/user/webhook tools, and authorization uses the caller's [`Actor`]
//! (API key or access token) rather than `CHARTER_MCP_ROLE`.

mod api_service;

mod dto;
pub use dto::{
    CreateRecordParams, CreateRecordResult, DeleteRecordParams, DeleteRecordResult, UpdateRecordParams,
    UpdateRecordResult,
};

#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub use api_service::*;
