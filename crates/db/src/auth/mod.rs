//! Better-Auth-compatible auth tables, row types, and CRUD clients. See
//! [`schema`] for the DDL entry points. Each per-table module exposes a row
//! struct (`*Row`), an insert input (`Create*`), and a client struct that
//! wraps an `Arc<dyn Database>` and issues SQL through the [`crate::Database`]
//! port, so auth queries pick up the same telemetry as the rest of the port.

mod account;
mod api_key;
mod invitation;
mod oauth_access_token;
mod oauth_application;
mod oauth_consent;
pub(crate) mod schema;
mod session;
mod token_throttle;
mod user;
mod verification;

pub use account::{AccountRow, Accounts, CreateAccount};
pub use api_key::{ApiKeyRow, ApiKeys, CreateApiKey};
pub use invitation::{
    CreateInvitation, InvitationRow, Invitations, STATUS_ACCEPTED, STATUS_CANCELLED,
    STATUS_EXPIRED, STATUS_PENDING,
};
pub use oauth_access_token::{CreateOauthAccessToken, OauthAccessTokenRow, OauthAccessTokens};
pub use oauth_application::{CreateOauthApplication, OauthApplicationRow, OauthApplications};
pub use oauth_consent::{CreateOauthConsent, OauthConsentRow, OauthConsents};
pub use session::{CreateSession, SessionRow, Sessions};
pub use token_throttle::{TokenThrottleRow, TokenThrottles};
pub use user::{CreateUser, UpdateUser, UserRow, Users};
pub use verification::{CreateVerification, VerificationRow, Verifications};
