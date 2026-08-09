//! Auth tables, row types, and their CRUD clients. See [`schema`] for the DDL.
//!
//! Each module here has a row struct (`*Row`), an insert input (`Create*`), and
//! a client that goes through the [`crate::Database`] port, so auth queries are
//! traced like everything else. Rows serialize as `camelCase` for the API.

mod account;
mod admin;
mod admin_identity;
mod api_key;
pub(crate) mod schema;
mod service_account;
mod session;
mod token_throttle;
mod user;

pub use account::{AccountRow, Accounts, CreateAccount};
pub use admin::{AdminRow, Admins, CreateAdmin};
pub use admin_identity::{AdminIdentities, AdminIdentityRow, LinkAdminIdentity};
pub use api_key::{ApiKeyOwner, ApiKeyRow, ApiKeys, CreateApiKey};
pub use service_account::{CreateServiceAccount, ServiceAccountRow, ServiceAccounts};
pub use session::{CreateSession, SessionRow, Sessions};
pub use token_throttle::{TokenThrottleRow, TokenThrottles};
pub use user::{CreateUser, UpdateUser, UserRow, Users};
