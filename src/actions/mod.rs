//! Operations shared by every way of managing Charter: the console and the MCP server.
//!
//! Actions validate their input, write through the models, dispatch events and return the result.
//! They never prompt or print, so callers decide how to ask for input and show the outcome.

pub mod assistant_metrics;
pub mod config;
pub mod fields;
pub mod ledger;
pub mod permissions;
pub mod pruning;
pub mod records;
pub mod resources;
pub mod roles;
pub mod users;
pub mod webhooks;
