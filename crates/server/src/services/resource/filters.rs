//! Row-level permission-filter/check evaluation, plus the `(role, action)` →
//! `PermissionRow` lookup and the field-projection helper shared by the read
//! path, the write-path row-ownership check, the mass-assignment guard in
//! [`super::checks`], and the `?include=` sideloader.

use std::collections::HashSet;

use db::{DbFilter, DbFilterOp, DbFilterValue, FieldKind, FieldRow, PermissionRow, Record};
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

/// One `filters`/`checks` array parsed into "no restriction", "nothing
/// qualifies" (the set was malformed or used an unsupported operator, so it
/// fails closed rather than silently allowing everything), or a concrete set
/// of clauses every one of which must hold.
enum Restriction {
    AllowAll,
    DenyAll,
    Clauses(Vec<Clause>),
}

struct Clause {
    field: String,
    op: ClauseOp,
    /// `None` for `is_null`/`is_not_null`, which need no comparison value.
    expected: Option<Expected>,
}

#[derive(Clone, Copy)]
enum ClauseOp {
    Eq,
    Neq,
    IsNull,
    IsNotNull,
}

enum Expected {
    /// Resolved against the acting principal at evaluation time.
    Claim(String),
    Literal(Value),
}

/// Parse a permission's `filters`/`checks` JSON array into a [`Restriction`].
///
/// `None`, a non-array, or an empty array means "no restriction." Any element
/// that isn't an object, is missing `field`, uses an unsupported operator, or
/// (for `eq`/`neq`) supplies neither `claim` nor `value`, fails the *whole*
/// set closed — a permission filter the server can't fully understand must
/// never be treated as looser than intended.
fn parse_restriction(value: Option<&Value>) -> Restriction {
    let Some(array) = value.and_then(Value::as_array) else {
        return Restriction::AllowAll;
    };
    if array.is_empty() {
        return Restriction::AllowAll;
    }

    let mut clauses = Vec::with_capacity(array.len());
    for entry in array {
        let Some(obj) = entry.as_object() else {
            tracing::warn!(?entry, "permission filter is not an object — rejecting");
            return Restriction::DenyAll;
        };
        let Some(field) = obj.get("field").and_then(Value::as_str) else {
            tracing::warn!(?entry, "permission filter is missing `field` — rejecting");
            return Restriction::DenyAll;
        };
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        let op = match operator {
            "eq" => ClauseOp::Eq,
            "neq" => ClauseOp::Neq,
            "is_null" => ClauseOp::IsNull,
            "is_not_null" => ClauseOp::IsNotNull,
            other => {
                tracing::warn!(
                    op = other,
                    "unsupported permission filter operator — rejecting"
                );
                return Restriction::DenyAll;
            }
        };
        let expected = match op {
            ClauseOp::IsNull | ClauseOp::IsNotNull => None,
            ClauseOp::Eq | ClauseOp::Neq => {
                if let Some(claim) = obj.get("claim").and_then(Value::as_str) {
                    Some(Expected::Claim(claim.to_owned()))
                } else if let Some(literal) = obj.get("value") {
                    Some(Expected::Literal(literal.clone()))
                } else {
                    tracing::warn!(
                        field,
                        "permission filter needs `claim` or `value` — rejecting"
                    );
                    return Restriction::DenyAll;
                }
            }
        };
        clauses.push(Clause {
            field: field.to_owned(),
            op,
            expected,
        });
    }
    Restriction::Clauses(clauses)
}

/// Check a record against a permission's `filters`. No filters means it
/// matches; a malformed or unsupported filter set matches nothing.
pub(super) fn row_matches_filters(
    record: &Record,
    filters: Option<&Value>,
    principal: Option<&Principal>,
) -> bool {
    match parse_restriction(filters) {
        Restriction::AllowAll => true,
        Restriction::DenyAll => false,
        Restriction::Clauses(clauses) => clauses
            .iter()
            .all(|clause| clause_matches(clause, record, principal)),
    }
}

fn clause_matches(clause: &Clause, record: &Record, principal: Option<&Principal>) -> bool {
    let actual = record.data.get(clause.field.as_str());
    match clause.op {
        ClauseOp::IsNull => actual.is_none_or(Value::is_null),
        ClauseOp::IsNotNull => actual.is_some_and(|v| !v.is_null()),
        // An unresolved claim (e.g. `id` for a service account) can't satisfy
        // either `eq` or `neq` — both fail closed rather than one of them
        // silently flipping to "matches everything."
        ClauseOp::Eq => resolve_expected(clause, principal).is_some_and(|e| actual == Some(&e)),
        ClauseOp::Neq => resolve_expected(clause, principal).is_some_and(|e| actual != Some(&e)),
    }
}

fn resolve_expected(clause: &Clause, principal: Option<&Principal>) -> Option<Value> {
    match clause.expected.as_ref() {
        Some(Expected::Claim(claim)) => resolve_claim(claim, principal),
        Some(Expected::Literal(value)) => Some(value.clone()),
        None => None,
    }
}

/// Look up what a `claim:` in a permission filter/check refers to, as a UUID
/// string.
///
/// `id` means the acting person, so a service account gets `None` and matches
/// nothing. Scope rows to a service account with `service_account_id` instead.
pub(super) fn resolve_claim(claim: &str, principal: Option<&Principal>) -> Option<Value> {
    let principal = principal?;
    match claim {
        "id" => principal
            .user_id()
            .map(|id| Value::String(id.to_string()))
            .or_else(|| {
                tracing::debug!(
                    "permission claims `id` but the caller is not a user — failing closed",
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

/// Outcome of translating a permission's `filters` into SQL-ready [`DbFilter`]s.
pub(super) enum DbFilterOutcome {
    /// No filters — list/count run unrestricted.
    AllowAll,
    /// The filter set was malformed, used an unsupported operator, or relies
    /// on a claim the caller can't satisfy — the query must match zero rows.
    MatchNone,
    Filters(Vec<DbFilter>),
}

/// Translate a permission's `filters` into `DbFilter`s for `index`/`count`, so
/// row-level scoping is enforced in SQL rather than only after fetching rows.
pub(super) fn filters_to_db(
    filters: Option<&Value>,
    principal: Option<&Principal>,
) -> DbFilterOutcome {
    match parse_restriction(filters) {
        Restriction::AllowAll => DbFilterOutcome::AllowAll,
        Restriction::DenyAll => DbFilterOutcome::MatchNone,
        Restriction::Clauses(clauses) => {
            let mut out = Vec::with_capacity(clauses.len());
            for clause in &clauses {
                match clause_to_db_filter(clause, principal) {
                    Some(filter) => out.push(filter),
                    None => return DbFilterOutcome::MatchNone,
                }
            }
            DbFilterOutcome::Filters(out)
        }
    }
}

fn clause_to_db_filter(clause: &Clause, principal: Option<&Principal>) -> Option<DbFilter> {
    let (op, value) = match clause.op {
        ClauseOp::IsNull => (DbFilterOp::IsNull, DbFilterValue::None),
        ClauseOp::IsNotNull => (DbFilterOp::IsNotNull, DbFilterValue::None),
        ClauseOp::Eq => (DbFilterOp::Eq, expected_db_value(clause, principal)?),
        ClauseOp::Neq => (DbFilterOp::Neq, expected_db_value(clause, principal)?),
    };
    Some(DbFilter {
        field: clause.field.clone(),
        // Permission-scoped fields are compared as JSONB text — the same
        // `(data->>'field')` accessor the row-level Rust comparison mirrors.
        kind: FieldKind::Text,
        op,
        value,
    })
}

fn expected_db_value(clause: &Clause, principal: Option<&Principal>) -> Option<DbFilterValue> {
    let expected = resolve_expected(clause, principal)?;
    Some(DbFilterValue::Text(value_to_text(&expected)))
}

/// Stringify a JSON value the way the row-level `==` comparison implicitly
/// does, so the SQL text filter agrees with the in-memory one.
fn value_to_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use db::auth::{ServiceAccountRow, UserRow};
    use db::{DbFilterOp, DbFilterValue, FieldRow, PermissionRow, Record};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::{
        DbFilterOutcome, filters_to_db, pick_permission, project_fields, row_matches_filters,
    };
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
    fn row_matches_filters_accepts_a_literal_value_match() {
        let rec = record(json!({ "status": "published" }));
        let filters = json!([{ "field": "status", "operator": "eq", "value": "published" }]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_rejects_a_literal_value_mismatch() {
        let rec = record(json!({ "status": "draft" }));
        let filters = json!([{ "field": "status", "operator": "eq", "value": "published" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_neq_rejects_an_equal_value() {
        let rec = record(json!({ "status": "draft" }));
        let filters = json!([{ "field": "status", "operator": "neq", "value": "draft" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_neq_accepts_a_different_value() {
        let rec = record(json!({ "status": "published" }));
        let filters = json!([{ "field": "status", "operator": "neq", "value": "draft" }]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_neq_fails_closed_for_an_unresolvable_claim() {
        // A service account can't satisfy `neq claim:id` either — the clause
        // must not flip to "matches everything" just because it's negated.
        let account_id = Uuid::new_v4();
        let rec = record(json!({ "owner_id": Uuid::new_v4().to_string() }));
        let filters = json!([{ "field": "owner_id", "operator": "neq", "claim": "id" }]);
        let principal = service_account_principal(account_id);
        assert!(!row_matches_filters(&rec, Some(&filters), Some(&principal)));
    }

    #[test]
    fn row_matches_filters_is_null_matches_an_absent_or_null_field() {
        let absent = record(json!({}));
        let null = record(json!({ "deleted_at": null }));
        let present = record(json!({ "deleted_at": "2024-01-01" }));
        let filters = json!([{ "field": "deleted_at", "operator": "is_null" }]);
        assert!(row_matches_filters(&absent, Some(&filters), None));
        assert!(row_matches_filters(&null, Some(&filters), None));
        assert!(!row_matches_filters(&present, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_is_not_null_matches_a_present_non_null_field() {
        let present = record(json!({ "deleted_at": "2024-01-01" }));
        let absent = record(json!({}));
        let filters = json!([{ "field": "deleted_at", "operator": "is_not_null" }]);
        assert!(row_matches_filters(&present, Some(&filters), None));
        assert!(!row_matches_filters(&absent, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_fails_closed_when_eq_has_neither_claim_nor_value() {
        let rec = record(json!({ "owner_id": "abc" }));
        let filters = json!([{ "field": "owner_id", "operator": "eq" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn filters_to_db_allows_all_when_absent() {
        assert!(matches!(
            filters_to_db(None, None),
            DbFilterOutcome::AllowAll
        ));
    }

    #[test]
    fn filters_to_db_allows_all_when_empty() {
        let filters = json!([]);
        assert!(matches!(
            filters_to_db(Some(&filters), None),
            DbFilterOutcome::AllowAll
        ));
    }

    #[test]
    fn filters_to_db_builds_an_eq_filter_from_a_resolved_claim() {
        let user_id = Uuid::new_v4();
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        let principal = principal_with_id(user_id);
        match filters_to_db(Some(&filters), Some(&principal)) {
            DbFilterOutcome::Filters(fs) => {
                assert_eq!(fs.len(), 1);
                assert_eq!(fs[0].field, "owner_id");
                assert_eq!(fs[0].op, DbFilterOp::Eq);
                assert!(
                    matches!(&fs[0].value, DbFilterValue::Text(s) if s == &user_id.to_string())
                );
            }
            DbFilterOutcome::AllowAll | DbFilterOutcome::MatchNone => {
                panic!("expected a concrete filter set")
            }
        }
    }

    #[test]
    fn filters_to_db_builds_a_neq_filter_from_a_literal_value() {
        let filters = json!([{ "field": "status", "operator": "neq", "value": "draft" }]);
        match filters_to_db(Some(&filters), None) {
            DbFilterOutcome::Filters(fs) => {
                assert_eq!(fs.len(), 1);
                assert_eq!(fs[0].op, DbFilterOp::Neq);
                assert!(matches!(&fs[0].value, DbFilterValue::Text(s) if s == "draft"));
            }
            DbFilterOutcome::AllowAll | DbFilterOutcome::MatchNone => {
                panic!("expected a concrete filter set")
            }
        }
    }

    #[test]
    fn filters_to_db_builds_is_null_and_is_not_null_with_no_value() {
        let filters = json!([{ "field": "deleted_at", "operator": "is_null" }]);
        match filters_to_db(Some(&filters), None) {
            DbFilterOutcome::Filters(fs) => {
                assert_eq!(fs.len(), 1);
                assert_eq!(fs[0].op, DbFilterOp::IsNull);
                assert!(matches!(fs[0].value, DbFilterValue::None));
            }
            DbFilterOutcome::AllowAll | DbFilterOutcome::MatchNone => {
                panic!("expected a concrete filter set")
            }
        }
    }

    #[test]
    fn filters_to_db_matches_none_on_an_unresolvable_claim() {
        let account_id = Uuid::new_v4();
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        let principal = service_account_principal(account_id);
        assert!(matches!(
            filters_to_db(Some(&filters), Some(&principal)),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_matches_none_on_a_malformed_entry() {
        let filters = json!(["not-an-object"]);
        assert!(matches!(
            filters_to_db(Some(&filters), None),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_matches_none_on_an_unsupported_operator() {
        let filters = json!([{ "field": "owner_id", "operator": "gt", "value": "x" }]);
        assert!(matches!(
            filters_to_db(Some(&filters), None),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_stringifies_number_and_bool_literals_as_text() {
        let filters = json!([{ "field": "views", "operator": "eq", "value": 5 }]);
        match filters_to_db(Some(&filters), None) {
            DbFilterOutcome::Filters(fs) => {
                assert!(matches!(&fs[0].value, DbFilterValue::Text(s) if s == "5"));
            }
            DbFilterOutcome::AllowAll | DbFilterOutcome::MatchNone => {
                panic!("expected a concrete filter set")
            }
        }

        let filters = json!([{ "field": "active", "operator": "eq", "value": true }]);
        match filters_to_db(Some(&filters), None) {
            DbFilterOutcome::Filters(fs) => {
                assert!(matches!(&fs[0].value, DbFilterValue::Text(s) if s == "true"));
            }
            DbFilterOutcome::AllowAll | DbFilterOutcome::MatchNone => {
                panic!("expected a concrete filter set")
            }
        }
    }
}
