//! Shared black-box harness: fresh database, `charter` binary, HTTP, and MCP clients.

#![expect(
    dead_code,
    unused_imports,
    reason = "harness API is consumed by later CLI, HTTP, and MCP suites"
)]

mod certs;
mod cli;
mod database;
mod mcp;
mod person;
mod world;

pub use certs::TestCerts;
pub use cli::{Cli, CliOutput};
pub use mcp::{McpHttp, McpStdio, PROTOCOL_VERSION, Reply};
pub use person::{Person, person, person_email, person_name};
pub use world::{FIXTURE, Http, World, fixture_path};
