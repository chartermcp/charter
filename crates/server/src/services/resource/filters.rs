//! Thin `Principal`-aware adapter over `registry::authz`, the shared home for
//! the `(role, action)` → `PermissionRow` lookup, field projection, and
//! row-filter evaluation. Keeps the call sites in [`super`], [`super::checks`],
//! and [`super::sideload`] unchanged (same names, same `Option<&Principal>`
//! signatures) while the actual logic lives where the MCP tool surface can
//! reuse it too.

use db::Record;
use registry::authz;
use serde_json::Value;

use crate::handlers::auth::principal::Principal;

pub(crate) use registry::authz::{DbFilterOutcome, pick_permission, project_fields};

/// Check a record against a permission's `filters`. No filters means it
/// matches; a malformed or unsupported filter set matches nothing.
pub(super) fn row_matches_filters(
    record: &Record,
    filters: Option<&Value>,
    principal: Option<&Principal>,
) -> bool {
    let claims = principal.map(|p| -> &dyn authz::Claims { p });
    authz::row_matches_filters(record, filters, claims)
}

/// Look up what a `claim:` in a permission filter/check refers to, as a UUID
/// string, via [`Principal`]'s [`authz::Claims`] impl.
pub(super) fn resolve_claim(claim: &str, principal: Option<&Principal>) -> Option<Value> {
    let claims = principal.map(|p| -> &dyn authz::Claims { p });
    authz::resolve_claim(claim, claims)
}

/// Translate a permission's `filters` into `DbFilter`s for `index`/`count`, so
/// row-level scoping is enforced in SQL rather than only after fetching rows.
pub(super) fn filters_to_db(
    filters: Option<&Value>,
    principal: Option<&Principal>,
) -> DbFilterOutcome {
    let claims = principal.map(|p| -> &dyn authz::Claims { p });
    authz::filters_to_db(filters, claims)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use db::Record;
    use db::auth::{ServiceAccountRow, UserRow};
    use serde_json::json;
    use uuid::Uuid;

    use super::row_matches_filters;
    use crate::handlers::auth::principal::{KeyOwner, Principal};

    fn record(data: serde_json::Value) -> Record {
        Record {
            id: Uuid::new_v4(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            deleted_at: None,
            data,
        }
    }

    fn principal_with_id(id: Uuid) -> Principal {
        Principal::ApiKey {
            owner: KeyOwner::User(UserRow {
                id,
                name: "Test User".to_owned(),
                email: "test@example.com".to_owned(),
                email_verified: true,
                image: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
                role: Some("user".to_owned()),
                banned: None,
                ban_reason: None,
                ban_expires: None,
            }),
        }
    }

    /// A key owned by a machine identity, which has no user id at all.
    fn service_account_principal(id: Uuid) -> Principal {
        Principal::ApiKey {
            owner: KeyOwner::ServiceAccount(ServiceAccountRow {
                id,
                name: "ci".to_owned(),
                description: None,
                role: "agent".to_owned(),
                disabled: false,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            }),
        }
    }

    #[test]
    fn row_matches_filters_accepts_a_row_whose_owner_claim_matches_the_principal() {
        let user_id = Uuid::new_v4();
        let rec = record(json!({ "owner_id": user_id.to_string() }));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        let principal = principal_with_id(user_id);
        assert!(row_matches_filters(&rec, Some(&filters), Some(&principal)));
    }

    #[test]
    fn row_matches_filters_rejects_a_row_whose_owner_claim_does_not_match() {
        let rec = record(json!({ "owner_id": Uuid::new_v4().to_string() }));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        let principal = principal_with_id(Uuid::new_v4());
        assert!(!row_matches_filters(&rec, Some(&filters), Some(&principal)));
    }

    /// A machine identity is nobody's stand-in: `claim: "id"` must resolve to
    /// nothing for it, so a permission scoped to "rows you own" yields no rows
    /// rather than quietly matching another identity's.
    #[test]
    fn row_matches_filters_fails_closed_for_a_service_account_on_the_id_claim() {
        let account_id = Uuid::new_v4();
        // The row is even "owned" by this account's id, and it still must not
        // match — `id` means the acting *user*, not whoever is acting.
        let rec = record(json!({ "owner_id": account_id.to_string() }));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        let principal = service_account_principal(account_id);

        assert!(!row_matches_filters(&rec, Some(&filters), Some(&principal)));
    }

    /// The escape hatch that makes the fail-closed rule above usable: a
    /// permission can scope rows to the acting service account explicitly.
    #[test]
    fn row_matches_filters_accepts_a_service_account_on_its_own_claim() {
        let account_id = Uuid::new_v4();
        let rec = record(json!({ "owner_id": account_id.to_string() }));
        let filters =
            json!([{ "field": "owner_id", "operator": "eq", "claim": "service_account_id" }]);
        let principal = service_account_principal(account_id);

        assert!(row_matches_filters(&rec, Some(&filters), Some(&principal)));
    }

    /// The mirror of the above: a human must not match a service-account claim.
    #[test]
    fn row_matches_filters_fails_closed_for_a_user_on_the_service_account_claim() {
        let user_id = Uuid::new_v4();
        let rec = record(json!({ "owner_id": user_id.to_string() }));
        let filters =
            json!([{ "field": "owner_id", "operator": "eq", "claim": "service_account_id" }]);
        let principal = principal_with_id(user_id);

        assert!(!row_matches_filters(&rec, Some(&filters), Some(&principal)));
    }

    /// An unknown claim name fails closed for a real principal too, not just
    /// for the `claims: None` case `registry::authz`'s own tests cover.
    #[test]
    fn row_matches_filters_fails_closed_on_an_unknown_claim() {
        let user_id = Uuid::new_v4();
        let rec = record(json!({ "owner_id": user_id.to_string() }));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "nonsense" }]);
        let principal = principal_with_id(user_id);

        assert!(!row_matches_filters(&rec, Some(&filters), Some(&principal)));
    }
}
