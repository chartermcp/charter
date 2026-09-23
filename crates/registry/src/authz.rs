//! Shared authorization logic for the `(role, action)` → [`PermissionRow`]
//! lookup, field projection, and row-level `filters` evaluation.
//!
//! Used by both the HTTP data plane and the MCP `get_record`/`list_records`
//! tools, so the two surfaces can't drift apart on what a role is allowed to
//! read. Claim resolution (what `claim: "id"` means) is deferred to the
//! [`Claims`] trait so this crate never depends on a concrete principal type.
//! A caller with no per-request identity (MCP has none) passes `None`, which
//! fails every claim-based filter closed rather than matching everything.

use std::collections::HashSet;

use db::{DbFilter, DbFilterOp, DbFilterValue, FieldKind, PermissionRow, Record, ResourceField};
use serde_json::Value;

/// Resolves a permission filter's `claim: "..."` to a value for whoever is
/// currently acting, or `None` if the claim doesn't apply to them.
pub trait Claims {
    fn resolve(&self, claim: &str) -> Option<Value>;
}

/// Action matched against `metadata_permissions.action`. Built from an HTTP verb by
/// `server`'s `context` module, or fixed to `Read` by the MCP tool surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Read,
    Create,
    Update,
    Delete,
    /// Distinct from `Create` so a role can write rows one at a time without
    /// uploading a CSV.
    Import,
}

impl Action {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Import => "import",
        }
    }
}

/// Find the `(role, action)` permission row for the caller, or `None` if the
/// role has no permission for that action on the resource.
pub fn pick_permission<'a>(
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
pub fn project_fields(fields: &[ResourceField], permission_fields: &Value) -> Vec<ResourceField> {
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
    Gt,
    Gte,
    Lt,
    Lte,
    In,
    Nin,
    IsNull,
    IsNotNull,
}

enum Expected {
    /// Resolved against the acting caller's [`Claims`] at evaluation time.
    Claim(String),
    Literal(Value),
}

/// Parse a permission's `filters`/`checks` JSON array into a [`Restriction`].
///
/// `None`, a non-array, or an empty array means "no restriction." Any element
/// that isn't an object, is missing `field`, uses an unsupported operator, or
/// (for `eq`/`neq`) supplies neither `claim` nor `value`, fails the *whole*
/// set closed — a permission filter this can't fully understand must never be
/// treated as looser than intended.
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
            tracing::warn!("permission filter entry is not an object — failing closed");
            return Restriction::DenyAll;
        };
        let Some(field) = obj.get("field").and_then(Value::as_str) else {
            tracing::warn!("permission filter entry has no `field` — failing closed");
            return Restriction::DenyAll;
        };
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        let op = match operator {
            "eq" => ClauseOp::Eq,
            "neq" => ClauseOp::Neq,
            "gt" => ClauseOp::Gt,
            "gte" => ClauseOp::Gte,
            "lt" => ClauseOp::Lt,
            "lte" => ClauseOp::Lte,
            "in" => ClauseOp::In,
            "nin" => ClauseOp::Nin,
            "is_null" => ClauseOp::IsNull,
            "is_not_null" => ClauseOp::IsNotNull,
            other => {
                tracing::warn!(
                    operator = other,
                    "unsupported permission filter operator — failing closed"
                );
                return Restriction::DenyAll;
            }
        };
        let expected = match op {
            ClauseOp::IsNull | ClauseOp::IsNotNull => None,
            ClauseOp::Eq
            | ClauseOp::Neq
            | ClauseOp::Gt
            | ClauseOp::Gte
            | ClauseOp::Lt
            | ClauseOp::Lte
            | ClauseOp::In
            | ClauseOp::Nin => {
                if let Some(claim) = obj.get("claim").and_then(Value::as_str) {
                    Some(Expected::Claim(claim.to_owned()))
                } else if let Some(literal) = obj.get("value") {
                    Some(Expected::Literal(literal.clone()))
                } else {
                    tracing::warn!(
                        field,
                        "permission filter has neither `claim` nor `value` — failing closed"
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
pub fn row_matches_filters(
    record: &Record,
    filters: Option<&Value>,
    claims: Option<&dyn Claims>,
) -> bool {
    match parse_restriction(filters) {
        Restriction::AllowAll => true,
        Restriction::DenyAll => false,
        Restriction::Clauses(clauses) => clauses
            .iter()
            .all(|clause| clause_matches(clause, record, claims)),
    }
}

fn clause_matches(clause: &Clause, record: &Record, claims: Option<&dyn Claims>) -> bool {
    let actual = record.data.get(clause.field.as_str());
    match clause.op {
        ClauseOp::IsNull => actual.is_none_or(Value::is_null),
        ClauseOp::IsNotNull => actual.is_some_and(|v| !v.is_null()),
        // An unresolved claim (no `Claims` at all, or the claim doesn't apply
        // to this caller) can't satisfy either `eq` or `neq` — both fail
        // closed rather than one of them silently flipping to "matches
        // everything."
        ClauseOp::Eq => resolve_expected(clause, claims).is_some_and(|e| actual == Some(&e)),
        ClauseOp::Neq => resolve_expected(clause, claims).is_some_and(|e| actual != Some(&e)),
        ClauseOp::Gt | ClauseOp::Gte | ClauseOp::Lt | ClauseOp::Lte => {
            let Some(expected) = resolve_expected(clause, claims) else {
                return false;
            };
            let Some(actual) = actual else {
                return false;
            };
            cmp_json(actual, &expected).is_some_and(|ord| match clause.op {
                ClauseOp::Gt => ord.is_gt(),
                ClauseOp::Gte => ord.is_ge(),
                ClauseOp::Lt => ord.is_lt(),
                ClauseOp::Lte => ord.is_le(),
                ClauseOp::Eq
                | ClauseOp::Neq
                | ClauseOp::In
                | ClauseOp::Nin
                | ClauseOp::IsNull
                | ClauseOp::IsNotNull => false,
            })
        }
        ClauseOp::In => list_contains(clause, claims, actual),
        ClauseOp::Nin => {
            resolve_expected(clause, claims).is_some() && !list_contains(clause, claims, actual)
        }
    }
}

fn list_contains(clause: &Clause, claims: Option<&dyn Claims>, actual: Option<&Value>) -> bool {
    let Some(expected) = resolve_expected(clause, claims) else {
        return false;
    };
    let Some(actual) = actual else {
        return false;
    };
    match expected {
        Value::Array(items) => items.iter().any(|item| item == actual),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => {
            expected == *actual
        }
    }
}

fn cmp_json(left: &Value, right: &Value) -> Option<std::cmp::Ordering> {
    match (left.as_f64(), right.as_f64()) {
        (Some(a), Some(b)) => a.partial_cmp(&b),
        _ => Some(value_to_text(left).cmp(&value_to_text(right))),
    }
}

fn resolve_expected(clause: &Clause, claims: Option<&dyn Claims>) -> Option<Value> {
    match clause.expected.as_ref() {
        Some(Expected::Claim(claim)) => resolve_claim(claim, claims),
        Some(Expected::Literal(value)) => Some(value.clone()),
        None => None,
    }
}

/// Resolve a `claim:` in a permission filter/check against the acting caller.
///
/// `claims: None` (no per-request identity — MCP has none) resolves every
/// claim to `None`, so a permission scoped by claim becomes unreadable rather
/// than unfiltered.
pub fn resolve_claim(claim: &str, claims: Option<&dyn Claims>) -> Option<Value> {
    let Some(claims) = claims else {
        // The MCP tool surface has no per-request principal, so every
        // claim-based filter excludes everything there. Logged because the
        // visible symptom is an empty result set with no error.
        tracing::warn!(claim, "no claim source for this caller — failing closed");
        return None;
    };
    claims.resolve(claim)
}

/// Outcome of translating a permission's `filters` into SQL-ready [`DbFilter`]s.
pub enum DbFilterOutcome {
    /// No filters — list/count run unrestricted.
    AllowAll,
    /// The filter set was malformed, used an unsupported operator, or relies
    /// on a claim the caller can't satisfy — the query must match zero rows.
    MatchNone,
    Filters(Vec<DbFilter>),
}

/// Translate a permission's `filters` into `DbFilter`s for a list/count
/// query, so row-level scoping is enforced in SQL rather than only after
/// fetching rows.
pub fn filters_to_db(filters: Option<&Value>, claims: Option<&dyn Claims>) -> DbFilterOutcome {
    match parse_restriction(filters) {
        Restriction::AllowAll => DbFilterOutcome::AllowAll,
        Restriction::DenyAll => DbFilterOutcome::MatchNone,
        Restriction::Clauses(clauses) => {
            let mut out = Vec::with_capacity(clauses.len());
            for clause in &clauses {
                match clause_to_db_filter(clause, claims) {
                    Some(filter) => out.push(filter),
                    None => return DbFilterOutcome::MatchNone,
                }
            }
            DbFilterOutcome::Filters(out)
        }
    }
}

fn clause_to_db_filter(clause: &Clause, claims: Option<&dyn Claims>) -> Option<DbFilter> {
    let (op, value) = match clause.op {
        ClauseOp::IsNull => (DbFilterOp::IsNull, DbFilterValue::None),
        ClauseOp::IsNotNull => (DbFilterOp::IsNotNull, DbFilterValue::None),
        ClauseOp::Eq => (DbFilterOp::Eq, expected_db_value(clause, claims)?),
        ClauseOp::Neq => (DbFilterOp::Neq, expected_db_value(clause, claims)?),
        ClauseOp::Gt => (DbFilterOp::Gt, expected_db_value(clause, claims)?),
        ClauseOp::Gte => (DbFilterOp::Gte, expected_db_value(clause, claims)?),
        ClauseOp::Lt => (DbFilterOp::Lt, expected_db_value(clause, claims)?),
        ClauseOp::Lte => (DbFilterOp::Lte, expected_db_value(clause, claims)?),
        ClauseOp::In => (DbFilterOp::In, expected_db_list(clause, claims)?),
        ClauseOp::Nin => (DbFilterOp::Nin, expected_db_list(clause, claims)?),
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

fn expected_db_list(clause: &Clause, claims: Option<&dyn Claims>) -> Option<DbFilterValue> {
    let expected = resolve_expected(clause, claims)?;
    let items = match expected {
        Value::Array(values) => values.iter().map(value_to_text).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => {
            vec![value_to_text(&expected)]
        }
    };
    Some(DbFilterValue::List(items))
}

fn expected_db_value(clause: &Clause, claims: Option<&dyn Claims>) -> Option<DbFilterValue> {
    let expected = resolve_expected(clause, claims)?;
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
    use std::collections::HashMap;

    use db::{DbFilterOp, DbFilterValue, PermissionRow, Record, ResourceField};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::{
        Action, Claims, DbFilterOutcome, filters_to_db, pick_permission, project_fields,
        row_matches_filters,
    };

    /// A fixed instant, so fixtures don't need `chrono` as a direct
    /// dependency of this crate — the timestamp round-trips through
    /// `db::*Row`'s own `Deserialize` impl instead of being constructed here.
    const FIXED_INSTANT: &str = "2024-01-01T00:00:00Z";

    /// A test-only [`Claims`] impl: resolves whatever name/value pairs the
    /// test wires up, standing in for a real principal.
    struct FakeClaims(HashMap<&'static str, Value>);

    impl Claims for FakeClaims {
        fn resolve(&self, claim: &str) -> Option<Value> {
            self.0.get(claim).cloned()
        }
    }

    fn field(name: &str) -> ResourceField {
        serde_json::from_value(json!({
            "id": Uuid::new_v4(),
            "field_id": Uuid::new_v4(),
            "resource_id": Uuid::new_v4(),
            "name": name,
            "field_type": "string",
            "required": false,
            "sortable": false,
            "searchable": false,
            "is_unique": false,
            "display_name": null,
            "description": null,
            "content_type": null,
            "default_value": null,
            "enum_values": null,
            "validations": null,
            "generated_from": null,
            "relations": null,
            "created_at": FIXED_INSTANT,
            "updated_at": FIXED_INSTANT,
        }))
        .expect("valid ResourceField fixture")
    }

    fn permission(role: &str, action: Action, fields: &Value) -> PermissionRow {
        serde_json::from_value(json!({
            "id": Uuid::new_v4(),
            "resource_id": Uuid::new_v4(),
            "role": role,
            "action": action.as_str(),
            "fields": fields,
            "filters": null,
            "checks": null,
            "created_at": FIXED_INSTANT,
            "updated_at": FIXED_INSTANT,
        }))
        .expect("valid PermissionRow fixture")
    }

    fn record(data: &Value) -> Record {
        serde_json::from_value(json!({
            "id": Uuid::new_v4(),
            "created_at": FIXED_INSTANT,
            "updated_at": FIXED_INSTANT,
            "deleted_at": null,
            "data": data,
        }))
        .expect("valid Record fixture")
    }

    #[test]
    fn pick_permission_finds_the_matching_role_and_action() {
        let rows = vec![
            permission("admin", Action::Read, &json!([])),
            permission("editor", Action::Update, &json!([])),
        ];
        let found = pick_permission(&rows, "editor", Action::Update);
        assert!(found.is_some());
        assert_eq!(found.unwrap().role, "editor");
    }

    #[test]
    fn pick_permission_returns_none_for_an_unmatched_role() {
        let rows = vec![permission("admin", Action::Read, &json!([]))];
        assert!(pick_permission(&rows, "guest", Action::Read).is_none());
    }

    #[test]
    fn pick_permission_returns_none_for_an_unmatched_action_on_a_matching_role() {
        let rows = vec![permission("admin", Action::Read, &json!([]))];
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
        let rec = record(&json!({ "owner_id": "abc" }));
        assert!(row_matches_filters(&rec, None, None));
    }

    #[test]
    fn row_matches_filters_accepts_an_empty_filter_array() {
        let rec = record(&json!({ "owner_id": "abc" }));
        let filters = json!([]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_accepts_a_row_whose_claim_matches() {
        let claims = FakeClaims(HashMap::from([("id", json!("owner-1"))]));
        let rec = record(&json!({ "owner_id": "owner-1" }));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        assert!(row_matches_filters(&rec, Some(&filters), Some(&claims)));
    }

    #[test]
    fn row_matches_filters_rejects_a_row_whose_claim_does_not_match() {
        let claims = FakeClaims(HashMap::from([("id", json!("owner-1"))]));
        let rec = record(&json!({ "owner_id": "someone-else" }));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), Some(&claims)));
    }

    /// The behavior MCP's `get_record`/`list_records` depend on: with no
    /// [`Claims`] at all, a claim-based filter can never be satisfied, so a
    /// caller with no per-request identity sees no rows rather than every row.
    #[test]
    fn row_matches_filters_fails_closed_with_no_claims() {
        let rec = record(&json!({ "owner_id": "owner-1" }));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_fails_closed_on_a_non_object_filter_entry() {
        let rec = record(&json!({}));
        let filters = json!(["not-an-object"]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_fails_closed_on_an_unsupported_operator() {
        let claims = FakeClaims(HashMap::from([("id", json!("abc"))]));
        let rec = record(&json!({ "owner_id": "abc" }));
        let filters = json!([{ "field": "owner_id", "operator": "regex", "claim": "id" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), Some(&claims)));
    }

    #[test]
    fn row_matches_filters_gt_compares_numbers() {
        let rec = record(&json!({ "views": 10 }));
        let filters = json!([{ "field": "views", "operator": "gt", "value": 5 }]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
        let filters = json!([{ "field": "views", "operator": "gt", "value": 10 }]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_in_matches_a_listed_value() {
        let rec = record(&json!({ "status": "published" }));
        let filters =
            json!([{ "field": "status", "operator": "in", "value": ["draft", "published"] }]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
        let filters = json!([{ "field": "status", "operator": "nin", "value": ["draft"] }]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_accepts_a_literal_value_match() {
        let rec = record(&json!({ "status": "published" }));
        let filters = json!([{ "field": "status", "operator": "eq", "value": "published" }]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_rejects_a_literal_value_mismatch() {
        let rec = record(&json!({ "status": "draft" }));
        let filters = json!([{ "field": "status", "operator": "eq", "value": "published" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_neq_rejects_an_equal_value() {
        let rec = record(&json!({ "status": "draft" }));
        let filters = json!([{ "field": "status", "operator": "neq", "value": "draft" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_neq_accepts_a_different_value() {
        let rec = record(&json!({ "status": "published" }));
        let filters = json!([{ "field": "status", "operator": "neq", "value": "draft" }]);
        assert!(row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_neq_fails_closed_for_an_unresolvable_claim() {
        // No claims at all: `neq claim:id` must not flip to "matches
        // everything" just because it's negated.
        let rec = record(&json!({ "owner_id": Uuid::new_v4().to_string() }));
        let filters = json!([{ "field": "owner_id", "operator": "neq", "claim": "id" }]);
        assert!(!row_matches_filters(&rec, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_is_null_matches_an_absent_or_null_field() {
        let absent = record(&json!({}));
        let null = record(&json!({ "deleted_at": null }));
        let present = record(&json!({ "deleted_at": "2024-01-01" }));
        let filters = json!([{ "field": "deleted_at", "operator": "is_null" }]);
        assert!(row_matches_filters(&absent, Some(&filters), None));
        assert!(row_matches_filters(&null, Some(&filters), None));
        assert!(!row_matches_filters(&present, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_is_not_null_matches_a_present_non_null_field() {
        let present = record(&json!({ "deleted_at": "2024-01-01" }));
        let absent = record(&json!({}));
        let filters = json!([{ "field": "deleted_at", "operator": "is_not_null" }]);
        assert!(row_matches_filters(&present, Some(&filters), None));
        assert!(!row_matches_filters(&absent, Some(&filters), None));
    }

    #[test]
    fn row_matches_filters_fails_closed_when_eq_has_neither_claim_nor_value() {
        let rec = record(&json!({ "owner_id": "abc" }));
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
        let claims = FakeClaims(HashMap::from([("id", json!("owner-1"))]));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        match filters_to_db(Some(&filters), Some(&claims)) {
            DbFilterOutcome::Filters(fs) => {
                assert_eq!(fs.len(), 1);
                assert_eq!(fs[0].field, "owner_id");
                assert_eq!(fs[0].op, DbFilterOp::Eq);
                assert!(matches!(&fs[0].value, DbFilterValue::Text(s) if s == "owner-1"));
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
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        assert!(matches!(
            filters_to_db(Some(&filters), None),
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
        let filters = json!([{ "field": "owner_id", "operator": "regex", "value": "x" }]);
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
