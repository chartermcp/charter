//! Identity context — persistence half (auth tables and CRUD clients).
//!
//! Application logic (password, OAuth, cookies, `Principal`) lives in
//! `charter_http::services::auth` / `charter_http::handlers::auth`. The data plane speaks
//! only [`crate::v1::Actor`]; do not pull HTTP principals into this module.
//! The DDL is in `crates/db/migrations/0003_auth.sql`.
//!
//! Each module here has a row struct (`*Row`), an insert input (`Create*`), and
//! a client that goes through the [`crate::db::Database`] port, so auth queries are
//! traced like everything else. Rows serialize as `camelCase` for the API.

mod account;
mod api_key;
mod session;
mod token_throttle;
mod user;

pub use account::{AccountRow, Accounts, CreateAccount};
pub use api_key::{ApiKeyRow, ApiKeys, CreateApiKey};
pub use session::{CreateSession, SessionRow, Sessions};
pub use token_throttle::{TokenThrottleRow, TokenThrottles};
pub use user::{CreateUser, UpdateUser, UserRow, Users};
