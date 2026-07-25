//! Social-login OAuth client (we are the OAuth 2.0 *client* here, not the
//! provider). Sub-modules by responsibility:
//! - `provider` — `Provider` enum + `ProviderConfig` + env loading.
//! - `pkce`     — RFC 7636 S256 verifier/challenge.
//! - `state`    — short-lived signed state cookie.
//! - `profile`  — provider-specific userinfo → normalized `OAuthProfile`.
//! - `flow`     — the `AuthService` authorize/callback business logic.

pub(crate) mod flow;
pub(crate) mod pkce;
pub(crate) mod profile;
pub(crate) mod provider;
pub(crate) mod state;

// The provider types now live in `server` and are surfaced as the public
// `api::{OAuthProviders, Provider, ProviderConfig}` facade from `crate::lib`.
// The OAuth flow code reaches them directly via `super::provider::*`, so there
// is no mod-level re-export here.
