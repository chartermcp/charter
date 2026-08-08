//! Social-login OAuth client (we are the OAuth 2.0 *client* here, not the
//! provider). Sub-modules by responsibility:
//! - `provider` — `OAuthProviders`/`Provider`/`ProviderConfig` + env loading.
//! - `pkce`     — RFC 7636 S256 verifier/challenge.
//! - `state`    — short-lived signed state cookie.
//! - `profile`  — provider-specific userinfo → normalized `OAuthProfile`.
//! - `flow`     — the authorize/callback business logic (methods on
//!   [`AuthState`](super::AuthState)).
//!
//! The provider config types are the canonical definitions (US-003); the flow
//! code drives [`AuthState`](super::AuthState) directly, with no separate
//! `AuthService` layer.

pub(crate) mod flow;
pub(crate) mod pkce;
pub(crate) mod profile;
pub(crate) mod provider;
pub(crate) mod state;

pub use provider::{OAuthProviders, Provider, ProviderConfig};
