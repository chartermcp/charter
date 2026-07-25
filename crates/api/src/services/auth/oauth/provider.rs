//! Social-login provider config types.
//!
//! The canonical `OAuthProviders` / `Provider` / `ProviderConfig` definitions
//! moved to the `server` crate (US-003, D2). This module re-exports them so the
//! OAuth flow code (`super::provider::*`) and the public `api::OAuthProviders` /
//! `api::ProviderConfig` facade keep resolving to the single definition in
//! `server`.

pub(crate) use server::{Provider, ProviderConfig};
