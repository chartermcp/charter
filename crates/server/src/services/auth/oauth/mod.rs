//! Social-login OAuth client (we are the OAuth 2.0 *client* here, not the
//! provider). Sub-modules by responsibility:
//! - `provider` — `OAuthProviders`/`Provider`/`ProviderConfig` + env loading.
//! - `pkce`     — RFC 7636 S256 verifier/challenge.
//! - `state`    — short-lived signed state cookie.
//! - `profile`  — provider-specific userinfo → normalized `OAuthProfile`.
//! - `flow`     — the authorize/callback business logic (methods on
//!   [`AuthState`](super::AuthState)).
//!
//! Ported from `crates/api/src/services/auth/oauth/**` (US-005). The provider
//! config types are the canonical definitions (US-003, D2); the flow code is
//! server-native (drives `AuthState` directly, no `AuthService` layer).

pub(crate) mod flow;
pub(crate) mod pkce;
pub(crate) mod profile;
pub(crate) mod provider;
pub(crate) mod state;

pub use provider::{OAuthProviders, Provider, ProviderConfig};
