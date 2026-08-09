//! Row-level permission-filter evaluation, plus the `(role, action)` →
//! `PermissionRow` lookup and the field-projection helper shared by the read
//! path, the write-path row-ownership check, and the `?include=` sideloader.

use std::collections::HashSet;

use db::{FieldRow, PermissionRow, Record};
use serde_json::Value;

use crate::context::Action;
use crate::handlers::auth::principal::Principal;

/// Find the `(role, action)` permission row for the caller, or `None` if the
/// role has no permission for that action on the resource.
pub(crate) fn pick_permission<'a>(
    permissions: &'a [PermissionRow],
    role: &str,
    action: Action,
) -> Option<&'a PermissionRow> {
    permissions
        .iter()
        .find(|p| p.role == role && p.action == action.as_str())
}

/// Intersect the resource's field rows with the permission's `fields` jsonb
/// array. A non-array or empty value yields "no fields visible", never
/// "all fields visible."
pub(crate) fn project_fields(fields: &[FieldRow], permission_fields: &Value) -> Vec<FieldRow> {
    let Some(allowed) = permission_fields.as_array() else {
        return Vec::new();
    };
    let allowed_names: HashSet<&str> = allowed.iter().filter_map(|v| v.as_str()).collect();
    fields
        .iter()
        .filter(|f| allowed_names.contains(f.name.as_str()))
        .cloned()
        .collect()
}

/// Check a record against a permission's filters. No filters means it matches.
///
/// Only `operator: eq` and `claim: id` are supported, which covers scoping rows
/// to their owner. Anything else matches nothing rather than everything.
pub(super) fn row_matches_filters(
    record: &Record,
    filters: Option<&Value>,
    principal: Option<&Principal>,
) -> bool {
    let Some(filter_array) = filters.and_then(Value::as_array) else {
        return true;
    };
    if filter_array.is_empty() {
        return true;
    }
    for filter in filter_array {
        let Some(obj) = filter.as_object() else {
            tracing::warn!(?filter, "permission filter is not an object — rejecting");
            return false;
        };
        let field = obj.get("field").and_then(Value::as_str).unwrap_or("");
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        let claim = obj.get("claim").and_then(Value::as_str);
        let expected = claim.and_then(|c| resolve_claim(c, principal));
        let actual = record.data.get(field);
        if !filter_op_matches(operator, actual, expected.as_ref()) {
            return false;
        }
    }
    true
}

/// Look up what a `claim:` in a permission filter refers to, as a UUID string.
///
/// `id` means the acting person, so a service account gets `None` and matches
/// nothing. Scope rows to a service account with `service_account_id` instead.
fn resolve_claim(claim: &str, principal: Option<&Principal>) -> Option<Value> {
    let principal = principal?;
    match claim {
        "id" => principal
            .user_id()
            .map(|id| Value::String(id.to_string()))
            .or_else(|| {
                tracing::debug!(
                    "permission filter claims `id` but the caller is not a user — failing closed",
                );
                None
            }),
        "service_account_id" => principal
            .service_account_id()
            .map(|id| Value::String(id.to_string())),
        other => {
            tracing::warn!(claim = other, "unknown permission claim — failing closed");
            None
        }
    }
}

fn filter_op_matches(op: &str, actual: Option<&Value>, expected: Option<&Value>) -> bool {
    match op {
        "eq" => match (actual, expected) {
            (Some(a), Some(e)) => a == e,
            _ => false,
        },
        other => {
            tracing::warn!(
                op = other,
                "unsupported row-filter operator — failing closed"
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use db::auth::{ServiceAccountRow, UserRow};
    use db::{FieldRow, PermissionRow, Record};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::{filter_op_matches, pick_permission, project_fields, row_matches_filters};
    use crate::context::Action;
    use crate::handlers::auth::principal::{KeyOwner, Principal};

    fn field(name: &str) -> FieldRow {
        FieldRow {
            id: Uuid::new_v4(),
            resource_id: Uuid::new_v4(),
            name: name.to_owned(),
            field_type: "string".to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            is_unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn permission(role: &str, action: Action, fields: Value) -> PermissionRow {
        PermissionRow {
            id: Uuid::new_v4(),
            resource_id: Uuid::new_v4(),
            role: role.to_owned(),
            action: action.as_str().to_owned(),
            fields,
            filters: None,
            checks: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn record(data: Value) -> Record {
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
    fn pick_permission_finds_the_matching_role_and_action() {
        let rows = vec![
            permission("admin", Action::Read, json!([])),
            permission("editor", Action::Update, json!([])),
        ];
        let found = pick_permission(&rows, "editor", Action::Update);
        assert!(found.is_some());
        assert_eq!(found.unwrap().role, "editor");
    }

    #[test]
    fn pick_permission_returns_none_for_an_unmatched_role() {
        let rows = vec![permission("admin", Action::Read, json!([]))];
        assert!(pick_permission(&rows, "guest", Action::Read).is_none());
    }

    #[test]
    fn pick_permission_returns_none_for_an_unmatched_action_on_a_matching_role() {
        let rows = vec![permission("admin", Action::Read, json!([]))];
        assert!(pick_permission(&rows, "admin", Action::Delete).is_none());
    }

    #[test]
    fn project_fields_keeps_only_names_listed_in_the_permission_array() {
        let fields = vec![field("title"), field("body"), field("secret")];
        let allowed = project_fields(&fields, &json!(["title", "body"]));
        let names: Vec<&str> = allowed.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["title", "body"]);
    }

    #[test]
    fn project_fields_is_empty_when_permission_fields_is_not_an_array() {
        let fields = vec![field("title")];
        assert!(project_fields(&fields, &Value::Null).is_empty());
    }

    #[test]
    fn project_fields_is_empty_when_permission_fields_is_an_empty_array() {
        let fields = vec![field("title")];
        assert!(project_fields(&fields, &json!([])).is_empty());
    }

    #[test]
    fn row_matches_filters_accepts_a_missing_filter_config() {
        let rec = record(json!({ "owner_id": "abc" }));
        assert!(row_matches_filters(&rec, None, None));
    }

    #[test]
    fn row_matches_filters_accepts_an_empty_filter_array() {
        let rec = record(json!({ "owner_id": "abc" }));
        let filters = json!([]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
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

    #[test]
    fn row_matches_filters_fails_closed_on_a_non_object_filter_entry() {
        let rec = record(json!({}));
        let filters = json!(["not-an-object"]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_fails_closed_on_an_unsupported_operator() {
        let rec = record(json!({ "owner_id": "abc" }));
        let filters = json!([{ "field": "owner_id", "operator": "gt", "claim": "id" }]);
        let principal = principal_with_id(Uuid::new_v4());
        assert!(!row_matches_filters(&rec, Some(&filters), Some(&principal)));
    }

    #[test]
    fn filter_op_matches_eq_requires_both_sides_present_and_equal() {
        let a = json!("x");
        assert!(filter_op_matches("eq", Some(&a), Some(&a)));
        assert!(!filter_op_matches("eq", Some(&a), Some(&json!("y"))));
        assert!(!filter_op_matches("eq", None, Some(&a)));
    }

    #[test]
    fn filter_op_matches_fails_closed_on_an_unknown_operator() {
        let a = json!("x");
        assert!(!filter_op_matches("contains", Some(&a), Some(&a)));
    }
}
