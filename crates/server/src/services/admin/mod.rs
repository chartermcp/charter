//! Control-plane authentication: check a bearer JWT, then match it to an
//! existing `admins` row.
//!
//! Shares nothing with the data plane's
//! [`Principal`](crate::handlers::auth::principal::Principal), so neither
//! plane's credentials work on the other.

pub(crate) mod config;
mod linking;

use std::sync::Arc;

use db::Database;
use db::auth::{AdminIdentities, Admins};
use oidc::{DevIssuer, Validator};

pub use config::AdminAuthConfig;
pub(crate) use linking::resolve_admin;

/// What control-plane auth needs to do its job.
///
/// No validator means the control plane is shut: nothing was configured, so
/// every request is refused. That is the default.
#[derive(Clone)]
pub struct AdminAuthState {
    db: Arc<dyn Database>,
    validator: Option<Arc<Validator>>,
    /// Only ever set under `charter dev`. Its presence is what decides whether
    /// a password login exists at all.
    dev_issuer: Option<Arc<DevIssuer>>,
}

impl AdminAuthState {
    /// A closed control plane. Every request will be refused.
    #[must_use]
    pub fn disabled(db: Arc<dyn Database>) -> Self {
        Self {
            db,
            validator: None,
            dev_issuer: None,
        }
    }

    /// Validate against a real identity provider, fetching its keys over HTTP.
    #[must_use]
    pub fn discovering(db: Arc<dyn Database>, config: oidc::OidcConfig) -> Self {
        let validator = Validator::discovering(config, reqwest::Client::new());
        Self {
            db,
            validator: Some(Arc::new(validator)),
            dev_issuer: None,
        }
    }

    /// Validate against an in-process dev issuer, using that issuer's own
    /// validator so the dev login runs the same checks production does.
    #[must_use]
    pub fn with_dev_issuer(db: Arc<dyn Database>, issuer: Arc<DevIssuer>) -> Self {
        Self {
            db,
            validator: Some(Arc::new(issuer.validator())),
            dev_issuer: Some(issuer),
        }
    }

    /// Build from environment configuration. A dev issuer, if given, wins — it
    /// is the one thing `charter dev` is expected to authenticate against.
    #[must_use]
    pub fn from_config(
        db: Arc<dyn Database>,
        config: &AdminAuthConfig,
        dev_issuer: Option<Arc<DevIssuer>>,
    ) -> Self {
        if let Some(issuer) = dev_issuer {
            return Self::with_dev_issuer(db, issuer);
        }
        let Some(oidc_config) = config.to_oidc() else {
            // Silent here: a dev issuer may still be swapped in afterwards, so
            // `Server::run` is the one that warns.
            return Self::disabled(db);
        };
        Self::discovering(db, oidc_config)
    }

    pub(crate) fn validator(&self) -> Option<&Validator> {
        self.validator.as_deref()
    }

    /// Whether anything can reach the control plane at all. `false` means every
    /// `/v1/metadata` request is refused.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.validator.is_some()
    }

    /// The dev issuer, if there is one. `Some` is what mounts
    /// `POST /api/admin/dev-token`; only `charter dev` can produce one.
    pub(crate) fn dev_issuer(&self) -> Option<&DevIssuer> {
        self.dev_issuer.as_deref()
    }

    pub(crate) fn admins(&self) -> Admins {
        Admins::new(Arc::clone(&self.db))
    }

    pub(crate) fn identities(&self) -> AdminIdentities {
        AdminIdentities::new(Arc::clone(&self.db))
    }
}
