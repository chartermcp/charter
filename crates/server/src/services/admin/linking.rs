//! Matching a validated token to an `admins` row.
//!
//! Signing in never creates an admin — the row has to exist already, via
//! `charter admin create`. An unclaimed row is claimed by the first sign-in with
//! a verified matching email, and only while it has no identities linked yet.

use db::auth::{AdminRow, LinkAdminIdentity};
use oidc::Claims;

use super::AdminAuthState;

/// Why a token didn't match a usable admin. For the log only — all of these
/// become the same `401`, so nobody can test which addresses are operators.
#[derive(Debug)]
pub(crate) enum AdminResolution {
    /// No such admin, or they're disabled.
    NotAnAdmin,
    /// No verified email, so no row can be claimed.
    NoVerifiedEmail,
    /// The matching admin already has an identity; use `admin link-identity`.
    AlreadyLinked,
    /// The lookup itself failed.
    Backend,
}

/// Find the admin these claims belong to, linking them on first sign-in.
pub(crate) async fn resolve_admin(
    state: &AdminAuthState,
    claims: &Claims,
) -> Result<AdminRow, AdminResolution> {
    let admins = state.admins();
    let identities = state.identities();

    // Already linked. Email is not consulted, so an address changing hands
    // can't affect an existing link.
    match identities.find(&claims.iss, &claims.sub).await {
        Ok(Some(identity)) => {
            return match admins.get(identity.admin_id).await {
                Ok(Some(admin)) if !admin.disabled => Ok(admin),
                Ok(Some(_)) => Err(AdminResolution::NotAnAdmin),
                // The delete cascade should have removed this row too.
                Ok(None) => {
                    tracing::error!(
                        admin_id = %identity.admin_id,
                        "admin_identities row outlived its admin",
                    );
                    Err(AdminResolution::NotAnAdmin)
                }
                Err(err) => {
                    tracing::error!(error = %err, "admin lookup failed");
                    Err(AdminResolution::Backend)
                }
            };
        }
        Ok(None) => {}
        Err(err) => {
            tracing::error!(error = %err, "admin identity lookup failed");
            return Err(AdminResolution::Backend);
        }
    }

    // First sign-in: only a verified address may claim a row.
    let Some(email) = claims.verified_email() else {
        tracing::warn!(
            issuer = %claims.iss,
            "control-plane token carries no verified email; refusing to claim an admin",
        );
        return Err(AdminResolution::NoVerifiedEmail);
    };

    let admin = match admins.find_by_email(email).await {
        Ok(Some(admin)) => admin,
        // Never create one. An unknown address just isn't an operator.
        Ok(None) => return Err(AdminResolution::NotAnAdmin),
        Err(err) => {
            tracing::error!(error = %err, "admin email lookup failed");
            return Err(AdminResolution::Backend);
        }
    };

    if admin.disabled {
        return Err(AdminResolution::NotAnAdmin);
    }

    match identities.count_for_admin(admin.id).await {
        Ok(0) => {}
        Ok(existing) => {
            tracing::warn!(
                admin_id = %admin.id,
                existing,
                issuer = %claims.iss,
                "refusing to auto-link a second identity by email match; \
                 use `charter admin link-identity`",
            );
            return Err(AdminResolution::AlreadyLinked);
        }
        Err(err) => {
            tracing::error!(error = %err, "admin identity count failed");
            return Err(AdminResolution::Backend);
        }
    }

    match identities
        .link(LinkAdminIdentity {
            admin_id: admin.id,
            issuer: claims.iss.clone(),
            subject: claims.sub.clone(),
            email: email.to_owned(),
        })
        .await
    {
        Ok(_) => {
            tracing::info!(
                admin_id = %admin.id,
                issuer = %claims.iss,
                "admin claimed by first sign-in",
            );
            Ok(admin)
        }
        // Two simultaneous first sign-ins race here and one loses. Refusing is
        // fine: a retry takes the already-linked path above.
        Err(err) => {
            tracing::warn!(error = %err, "admin identity link failed");
            Err(AdminResolution::Backend)
        }
    }
}
