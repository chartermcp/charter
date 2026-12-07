//! Shared authorization logic for the `(role, action)` → [`PermissionRow`]
//! lookup, field projection, and translating row-level `filters` into SQL.
//!
//! Used by both the HTTP data plane and the MCP `get_record`/`list_records`
//! tools, so the two surfaces can't drift apart on what a role is allowed to
//! read. Claim resolution (what `claim: "id"` means) is deferred to the
//! [`Claims`] trait so this crate never depends on a concrete principal type.
//! A caller with no per-request identity (MCP has none) passes `None`, which
//! fails every claim-based filter closed rather than matching everything.

use std::collections::HashSet;

use crate::db::{
    DbFilter, DbFilterOp, DbFilterValue, DbRefTableSubquery, FieldKind, PermissionRow, ResourceField,
    is_safe_field_name,
};
use kernel::types::FieldType;
use serde_json::{Map, Value};

/// Action matched against `metadata_permissions.action` — same vocabulary as
/// [`kernel::types::Action`].
pub use kernel::types::Action;

/// Resolves a permission filter's `claim: "..."` to a value for whoever is
/// currently acting, or `None` if the claim doesn't apply to them.
pub trait Claims {
    fn resolve(&self, claim: &str) -> Option<Value>;
}

/// Find the `(role, action)` permission row for the caller, or `None` if the
/// role has no permission for that action on the resource.
pub fn pick_permission<'a>(permissions: &'a [PermissionRow], role: &str, action: Action) -> Option<&'a PermissionRow> {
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
/// of clauses every one of which must hold (AND). An `_or` clause expands to
/// an OR of nested atoms at evaluation time.
enum Restriction {
    AllowAll,
    DenyAll,
    Clauses(Vec<Clause>),
}

enum Clause {
    /// Comparison against a field on the row being authorized.
    Atom(AtomClause),
    /// OR of nested atom clauses (`operator = "_or"`). Nested `_or` is rejected.
    Or(Vec<AtomClause>),
}

struct AtomClause {
    field: String,
    op: ClauseOp,
    /// `None` for `is_null`/`is_not_null`, which need no comparison value.
    expected: Option<Expected>,
    /// Related-table membership subquery (`refTable`). Only valid with `in`/`nin`.
    ref_table: Option<RefTable>,
}

#[derive(Clone)]
struct RefTable {
    table: String,
    field: String,
    claim_field: String,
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
/// that isn't an object, is missing `field`, uses an unsupported operator,
/// carries an unusable `refTable`, or (for value-taking ops) supplies neither
/// `claim` nor `value`, fails the *whole* set closed — a permission filter
/// this can't fully understand must never be treated as looser than intended.
fn parse_restriction(value: Option<&Value>) -> Restriction {
    let Some(array) = value.and_then(Value::as_array) else {
        return Restriction::AllowAll;
    };
    if array.is_empty() {
        return Restriction::AllowAll;
    }

    let mut clauses = Vec::with_capacity(array.len());
    for entry in array {
        match parse_clause(entry, false) {
            Some(clause) => clauses.push(clause),
            None => return Restriction::DenyAll,
        }
    }
    Restriction::Clauses(clauses)
}

fn parse_clause(entry: &Value, inside_or: bool) -> Option<Clause> {
    let Some(obj) = entry.as_object() else {
        tracing::warn!("permission filter entry is not an object — failing closed");
        return None;
    };
    let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
    if operator == "_or" {
        if inside_or {
            tracing::warn!("nested `_or` in a permission filter — failing closed");
            return None;
        }
        return parse_or_clause(obj);
    }
    parse_atom_clause(obj).map(Clause::Atom)
}

fn parse_or_clause(obj: &Map<String, Value>) -> Option<Clause> {
    // Group-level field/claim/value/refTable would be ambiguous with the nested
    // arms — reject rather than silently ignore.
    for forbidden in ["field", "claim", "value", "refTable", "ref_table"] {
        if obj.contains_key(forbidden) {
            tracing::warn!(
                key = forbidden,
                "`_or` group must not set `{forbidden}` — failing closed"
            );
            return None;
        }
    }
    let Some(nested) = obj.get("filters").and_then(Value::as_array) else {
        tracing::warn!("`_or` permission filter is missing a `filters` array — failing closed");
        return None;
    };
    if nested.is_empty() {
        tracing::warn!("`_or` permission filter has an empty `filters` array — failing closed");
        return None;
    }
    let mut atoms = Vec::with_capacity(nested.len());
    for entry in nested {
        match parse_clause(entry, true)? {
            Clause::Atom(atom) => atoms.push(atom),
            Clause::Or(_) => {
                tracing::warn!("nested `_or` in a permission filter — failing closed");
                return None;
            }
        }
    }
    Some(Clause::Or(atoms))
}

fn parse_atom_clause(obj: &Map<String, Value>) -> Option<AtomClause> {
    let Some(field) = obj.get("field").and_then(Value::as_str) else {
        tracing::warn!("permission filter entry has no `field` — failing closed");
        return None;
    };
    if !is_safe_field_name(field) {
        tracing::warn!(
            field,
            "permission filter field is not a safe identifier — failing closed"
        );
        return None;
    }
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
            return None;
        }
    };

    let Ok(ref_table) = parse_ref_table(obj) else {
        return None;
    };
    if ref_table.is_some() && !matches!(op, ClauseOp::In | ClauseOp::Nin) {
        tracing::warn!(
            field,
            operator,
            "`refTable` is only valid with `in` or `nin` — failing closed"
        );
        return None;
    }

    let expected = match op {
        ClauseOp::IsNull | ClauseOp::IsNotNull => {
            if ref_table.is_some() {
                tracing::warn!(field, "`refTable` is not valid on null checks — failing closed");
                return None;
            }
            None
        }
        ClauseOp::Eq
        | ClauseOp::Neq
        | ClauseOp::Gt
        | ClauseOp::Gte
        | ClauseOp::Lt
        | ClauseOp::Lte
        | ClauseOp::In
        | ClauseOp::Nin => {
            if ref_table.is_some() {
                // Membership subquery is scoped by claim; a literal `value`
                // alongside `refTable` is ambiguous and rejected.
                if obj.contains_key("value") {
                    tracing::warn!(field, "`refTable` filters must not also set `value` — failing closed");
                    return None;
                }
                let Some(claim) = obj.get("claim").and_then(Value::as_str) else {
                    tracing::warn!(field, "`refTable` filter requires `claim` — failing closed");
                    return None;
                };
                Some(Expected::Claim(claim.to_owned()))
            } else if let Some(claim) = obj.get("claim").and_then(Value::as_str) {
                Some(Expected::Claim(claim.to_owned()))
            } else if let Some(literal) = obj.get("value") {
                Some(Expected::Literal(literal.clone()))
            } else {
                tracing::warn!(
                    field,
                    "permission filter has neither `claim` nor `value` — failing closed"
                );
                return None;
            }
        }
    };
    Some(AtomClause {
        field: field.to_owned(),
        op,
        expected,
        ref_table,
    })
}

/// Parse `refTable` / `ref_table`. `Ok(None)` when absent; `Err(())` when
/// present but unusable (fail closed).
fn parse_ref_table(obj: &Map<String, Value>) -> Result<Option<RefTable>, ()> {
    let Some(raw) = obj.get("refTable").or_else(|| obj.get("ref_table")) else {
        return Ok(None);
    };
    let Some(rt) = raw.as_object() else {
        tracing::warn!("permission `refTable` is not an object — failing closed");
        return Err(());
    };
    let Some(table) = rt.get("table").and_then(Value::as_str).map(str::trim) else {
        tracing::warn!("permission `refTable` is missing `table` — failing closed");
        return Err(());
    };
    let Some(field) = rt.get("field").and_then(Value::as_str).map(str::trim) else {
        tracing::warn!("permission `refTable` is missing `field` — failing closed");
        return Err(());
    };
    let Some(claim_field) = rt
        .get("claimField")
        .or_else(|| rt.get("claim_field"))
        .and_then(Value::as_str)
        .map(str::trim)
    else {
        tracing::warn!("permission `refTable` is missing `claimField` — failing closed");
        return Err(());
    };
    if table.is_empty() || field.is_empty() || claim_field.is_empty() {
        tracing::warn!("permission `refTable` has an empty key — failing closed");
        return Err(());
    }
    if !is_safe_field_name(table) || !is_safe_field_name(field) || !is_safe_field_name(claim_field) {
        tracing::warn!(
            table,
            field,
            claim_field,
            "permission `refTable` has an unsafe identifier — failing closed"
        );
        return Err(());
    }
    if table.starts_with(crate::db::RESERVED_TABLE_PREFIX) || table.starts_with(crate::db::RELATION_JUNCTION_PREFIX) {
        tracing::warn!(
            table,
            "permission `refTable.table` uses a reserved prefix — failing closed"
        );
        return Err(());
    }
    Ok(Some(RefTable {
        table: table.to_owned(),
        field: field.to_owned(),
        claim_field: claim_field.to_owned(),
    }))
}

fn resolve_expected(clause: &AtomClause, claims: Option<&dyn Claims>) -> Option<Value> {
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
    /// No filters — the query runs unrestricted.
    AllowAll,
    /// The filter set was malformed, named a field the resource doesn't have,
    /// used an unsupported operator, or relies on a claim the caller can't
    /// satisfy — the query must match zero rows.
    MatchNone,
    Filters(Vec<DbFilter>),
}

/// Translate a permission's `filters` into `DbFilter`s, the only row-level
/// scoping path: reads, writes, and deletes all enforce the same predicates in
/// SQL rather than re-comparing values in Rust.
///
/// `fields` supplies the comparison type for each clause, and need not be the
/// caller's *visible* fields — a permission may scope on a column it doesn't
/// expose. A clause naming a field not on the resource yields
/// [`DbFilterOutcome::MatchNone`].
pub fn filters_to_db(
    filters: Option<&Value>,
    claims: Option<&dyn Claims>,
    fields: &[ResourceField],
) -> DbFilterOutcome {
    match parse_restriction(filters) {
        Restriction::AllowAll => DbFilterOutcome::AllowAll,
        Restriction::DenyAll => DbFilterOutcome::MatchNone,
        Restriction::Clauses(clauses) => {
            let mut out = Vec::with_capacity(clauses.len());
            for clause in &clauses {
                match clause_to_db_filter(clause, claims, fields) {
                    Some(filter) => out.push(filter),
                    None => return DbFilterOutcome::MatchNone,
                }
            }
            DbFilterOutcome::Filters(out)
        }
    }
}

/// How a declared field type is compared in SQL, or `None` for a type outside
/// the registry vocabulary.
fn kind_of(field_type: &str) -> Option<FieldKind> {
    FieldType::parse(field_type)
        .map(FieldType::sql_kind)
        .map(FieldKind::from)
}

fn clause_to_db_filter(clause: &Clause, claims: Option<&dyn Claims>, fields: &[ResourceField]) -> Option<DbFilter> {
    match clause {
        Clause::Atom(atom) => atom_to_db_filter(atom, claims, fields),
        Clause::Or(atoms) => {
            let mut group = Vec::with_capacity(atoms.len());
            for atom in atoms {
                group.push(atom_to_db_filter(atom, claims, fields)?);
            }
            Some(DbFilter {
                field: "_or".to_owned(),
                kind: FieldKind::Text,
                op: DbFilterOp::Eq,
                value: DbFilterValue::None,
                column: None,
                relation: None,
                ref_table: None,
                or_group: Some(group),
            })
        }
    }
}

fn atom_to_db_filter(clause: &AtomClause, claims: Option<&dyn Claims>, fields: &[ResourceField]) -> Option<DbFilter> {
    let kind = if let Some(column) = crate::db::DbColumn::parse(&clause.field) {
        column.kind()
    } else {
        let Some(field) = fields.iter().find(|f| f.name == clause.field) else {
            tracing::warn!(
                field = clause.field.as_str(),
                "permission filter names a field the resource does not have — matching no rows"
            );
            return None;
        };
        let Some(kind) = kind_of(&field.field_type) else {
            tracing::warn!(
                field = clause.field.as_str(),
                field_type = field.field_type.as_str(),
                "permission filter names a field of unknown type — matching no rows"
            );
            return None;
        };
        kind
    };

    let column = crate::db::DbColumn::parse(&clause.field);

    let (op, value, ref_table) = match (&clause.op, &clause.ref_table) {
        (ClauseOp::IsNull, None) => (DbFilterOp::IsNull, DbFilterValue::None, None),
        (ClauseOp::IsNotNull, None) => (DbFilterOp::IsNotNull, DbFilterValue::None, None),
        (ClauseOp::Eq, None) => (DbFilterOp::Eq, expected_db_value(clause, claims, kind)?, None),
        (ClauseOp::Neq, None) => (DbFilterOp::Neq, expected_db_value(clause, claims, kind)?, None),
        (ClauseOp::Gt, None) => (DbFilterOp::Gt, expected_db_value(clause, claims, kind)?, None),
        (ClauseOp::Gte, None) => (DbFilterOp::Gte, expected_db_value(clause, claims, kind)?, None),
        (ClauseOp::Lt, None) => (DbFilterOp::Lt, expected_db_value(clause, claims, kind)?, None),
        (ClauseOp::Lte, None) => (DbFilterOp::Lte, expected_db_value(clause, claims, kind)?, None),
        (ClauseOp::In, None) => (DbFilterOp::In, expected_db_list(clause, claims, kind)?, None),
        (ClauseOp::Nin, None) => (DbFilterOp::Nin, expected_db_list(clause, claims, kind)?, None),
        (ClauseOp::In | ClauseOp::Nin, Some(rt)) => {
            // Claim scopes the subquery; bind it as text against claim_field.
            let claim_value = expected_db_value(clause, claims, FieldKind::Text)?;
            let DbFilterValue::Text(_) = &claim_value else {
                tracing::warn!(
                    field = clause.field.as_str(),
                    "refTable claim did not resolve to text — matching no rows"
                );
                return None;
            };
            let op = match clause.op {
                ClauseOp::In => DbFilterOp::In,
                ClauseOp::Nin => DbFilterOp::Nin,
                ClauseOp::Eq
                | ClauseOp::Neq
                | ClauseOp::Gt
                | ClauseOp::Gte
                | ClauseOp::Lt
                | ClauseOp::Lte
                | ClauseOp::IsNull
                | ClauseOp::IsNotNull => unreachable!("refTable only pairs with in/nin"),
            };
            (
                op,
                claim_value,
                Some(DbRefTableSubquery {
                    table: rt.table.clone(),
                    field: rt.field.clone(),
                    claim_field: rt.claim_field.clone(),
                }),
            )
        }
        (_, Some(_)) => {
            tracing::warn!(
                field = clause.field.as_str(),
                "refTable paired with an unsupported operator — matching no rows"
            );
            return None;
        }
    };
    Some(DbFilter {
        field: clause.field.clone(),
        kind,
        op,
        value,
        column,
        relation: None,
        ref_table,
        or_group: None,
    })
}

/// `IN`/`NIN` bind a `text[]` the SQL layer casts to the element type, so every
/// item is rendered as text — but an item that can't be that type at all (a
/// word where the field is a number) fails the clause closed instead of
/// reaching Postgres as a cast error.
fn expected_db_list(clause: &AtomClause, claims: Option<&dyn Claims>, kind: FieldKind) -> Option<DbFilterValue> {
    let expected = resolve_expected(clause, claims)?;
    let values: Vec<Value> = match expected {
        Value::Array(values) => values,
        other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_)) => vec![other],
    };
    let items = values
        .iter()
        .map(|v| typed_text(v, kind))
        .collect::<Option<Vec<String>>>()?;
    Some(DbFilterValue::List(items))
}

fn expected_db_value(clause: &AtomClause, claims: Option<&dyn Claims>, kind: FieldKind) -> Option<DbFilterValue> {
    let expected = resolve_expected(clause, claims)?;
    match kind {
        FieldKind::Text => Some(DbFilterValue::Text(value_to_text(&expected))),
        FieldKind::Timestamp => timestamp_text(&expected).map(DbFilterValue::Text),
        FieldKind::Number => as_number(&expected).map(DbFilterValue::Number),
        FieldKind::Boolean => as_bool(&expected).map(DbFilterValue::Bool),
    }
}

/// The text form of a filter literal for a field of `kind`, or `None` when the
/// literal can't be that type.
fn typed_text(value: &Value, kind: FieldKind) -> Option<String> {
    match kind {
        FieldKind::Text => Some(value_to_text(value)),
        FieldKind::Timestamp => timestamp_text(value),
        FieldKind::Number => as_number(value).map(|n| n.to_string()),
        FieldKind::Boolean => as_bool(value).map(|b| b.to_string()),
    }
}

/// A literal `::timestamptz` will accept, or `None` so the clause fails closed.
/// The same check the public query grammar applies, because a value only one of
/// them takes is either a 500 or a silently different row set.
fn timestamp_text(value: &Value) -> Option<String> {
    let text = value_to_text(value);
    crate::db::is_timestamp_literal(&text).then_some(text)
}

/// A permission's literals come from hand-authored TOML/JSON, where `"10"` is
/// a common way to write a number, so a numeric string counts.
fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

fn as_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        Value::Null | Value::Number(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

/// Stringify a JSON value for a text-compared column: a JSON string keeps its
/// contents, anything else takes its JSON form.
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

    use crate::db::{DbFilterOp, DbFilterValue, FieldKind, PermissionRow, ResourceField};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::{Action, Claims, DbFilterOutcome, filters_to_db, pick_permission, project_fields};

    /// A fixed instant, so fixtures don't need `chrono` as a direct
    /// dependency of this crate — the timestamp round-trips through
    /// `crate::db::*Row`'s own `Deserialize` impl instead of being constructed here.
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
        typed_field(name, "string")
    }

    fn typed_field(name: &str, field_type: &str) -> ResourceField {
        serde_json::from_value(json!({
            "id": Uuid::new_v4(),
            "field_id": Uuid::new_v4(),
            "resource_id": Uuid::new_v4(),
            "name": name,
            "field_type": field_type,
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

    /// The single clause `filters_to_db` produced, or a panic naming what came
    /// back instead.
    fn only_filter(outcome: DbFilterOutcome) -> crate::db::DbFilter {
        match outcome {
            DbFilterOutcome::Filters(mut fs) => {
                assert_eq!(fs.len(), 1);
                fs.remove(0)
            }
            DbFilterOutcome::AllowAll => panic!("expected a concrete filter set, got AllowAll"),
            DbFilterOutcome::MatchNone => panic!("expected a concrete filter set, got MatchNone"),
        }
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
        assert_eq!(project_fields(&fields, &Value::Null).len(), 0);
    }

    #[test]
    fn project_fields_is_empty_when_permission_fields_is_an_empty_array() {
        let fields = vec![field("title")];
        assert_eq!(project_fields(&fields, &json!([])).len(), 0);
    }

    #[test]
    fn filters_to_db_allows_all_when_absent() {
        assert!(matches!(filters_to_db(None, None, &[]), DbFilterOutcome::AllowAll));
    }

    #[test]
    fn filters_to_db_allows_all_when_empty() {
        let filters = json!([]);
        assert!(matches!(
            filters_to_db(Some(&filters), None, &[]),
            DbFilterOutcome::AllowAll
        ));
    }

    #[test]
    fn filters_to_db_builds_an_eq_filter_from_a_resolved_claim() {
        let claims = FakeClaims(HashMap::from([("id", json!("owner-1"))]));
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        let fields = vec![typed_field("owner_id", "uuid")];
        let filter = only_filter(filters_to_db(Some(&filters), Some(&claims), &fields));
        assert_eq!(filter.field, "owner_id");
        assert_eq!(filter.op, DbFilterOp::Eq);
        assert!(matches!(&filter.value, DbFilterValue::Text(s) if s == "owner-1"));
    }

    #[test]
    fn filters_to_db_builds_a_neq_filter_from_a_literal_value() {
        let filters = json!([{ "field": "status", "operator": "neq", "value": "draft" }]);
        let fields = vec![typed_field("status", "enum")];
        let filter = only_filter(filters_to_db(Some(&filters), None, &fields));
        assert_eq!(filter.op, DbFilterOp::Neq);
        assert!(matches!(&filter.value, DbFilterValue::Text(s) if s == "draft"));
    }

    #[test]
    fn filters_to_db_builds_is_null_with_no_value() {
        let filters = json!([{ "field": "deleted_at", "operator": "is_null" }]);
        let fields = vec![typed_field("deleted_at", "datetime")];
        let filter = only_filter(filters_to_db(Some(&filters), None, &fields));
        assert_eq!(filter.op, DbFilterOp::IsNull);
        assert!(matches!(filter.value, DbFilterValue::None));
    }

    /// A permission's literals are hand-authored, so one can be junk. The
    /// clause has to fail closed instead of reaching Postgres as a cast error.
    #[test]
    fn filters_to_db_matches_none_on_an_unreadable_timestamp_literal() {
        let fields = vec![typed_field("closes_at", "datetime")];
        for bad in [json!("tomorrow"), json!("12:34:56"), json!(1_717_200_000)] {
            let filters = json!([{ "field": "closes_at", "operator": "gt", "value": bad }]);
            assert!(
                matches!(filters_to_db(Some(&filters), None, &fields), DbFilterOutcome::MatchNone),
                "{bad} is not a timestamp Postgres would accept"
            );
        }
    }

    #[test]
    fn filters_to_db_keeps_a_readable_timestamp_literal() {
        let fields = vec![typed_field("closes_at", "datetime")];
        let filters = json!([{ "field": "closes_at", "operator": "gt", "value": "2024-06-01T00:00:00Z" }]);
        let filter = only_filter(filters_to_db(Some(&filters), None, &fields));
        assert_eq!(filter.kind, FieldKind::Timestamp);
        assert!(matches!(&filter.value, DbFilterValue::Text(s) if s == "2024-06-01T00:00:00Z"));
    }

    #[test]
    fn filters_to_db_matches_none_on_an_unresolvable_claim() {
        let filters = json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }]);
        let fields = vec![typed_field("owner_id", "uuid")];
        assert!(matches!(
            filters_to_db(Some(&filters), None, &fields),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_matches_none_on_a_malformed_entry() {
        let filters = json!(["not-an-object"]);
        assert!(matches!(
            filters_to_db(Some(&filters), None, &[]),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_matches_none_on_an_unsupported_operator() {
        let filters = json!([{ "field": "owner_id", "operator": "regex", "value": "x" }]);
        let fields = vec![typed_field("owner_id", "uuid")];
        assert!(matches!(
            filters_to_db(Some(&filters), None, &fields),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_matches_none_when_the_field_is_not_on_the_resource() {
        let filters = json!([{ "field": "ghost", "operator": "eq", "value": "x" }]);
        let fields = vec![typed_field("owner_id", "uuid")];
        assert!(matches!(
            filters_to_db(Some(&filters), None, &fields),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_matches_none_when_the_field_type_is_unknown() {
        let filters = json!([{ "field": "weird", "operator": "eq", "value": "x" }]);
        let fields = vec![typed_field("weird", "spaceship")];
        assert!(matches!(
            filters_to_db(Some(&filters), None, &fields),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_compares_a_number_field_numerically_not_as_text() {
        let filters = json!([{ "field": "level", "operator": "gte", "value": 10 }]);
        let fields = vec![typed_field("level", "number")];
        let filter = only_filter(filters_to_db(Some(&filters), None, &fields));
        assert_eq!(filter.kind, FieldKind::Number);
        assert!(matches!(filter.value, DbFilterValue::Number(n) if (n - 10.0).abs() < f64::EPSILON));
    }

    #[test]
    fn filters_to_db_matches_none_when_a_number_field_is_filtered_by_a_word() {
        let filters = json!([{ "field": "level", "operator": "gte", "value": "high" }]);
        let fields = vec![typed_field("level", "number")];
        assert!(matches!(
            filters_to_db(Some(&filters), None, &fields),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_compares_a_boolean_field_as_a_boolean() {
        let filters = json!([{ "field": "active", "operator": "eq", "value": true }]);
        let fields = vec![typed_field("active", "boolean")];
        let filter = only_filter(filters_to_db(Some(&filters), None, &fields));
        assert_eq!(filter.kind, FieldKind::Boolean);
        assert!(matches!(filter.value, DbFilterValue::Bool(true)));
    }

    #[test]
    fn filters_to_db_renders_an_in_list_of_numbers_for_a_number_field() {
        let filters = json!([{ "field": "level", "operator": "in", "value": [1, 2] }]);
        let fields = vec![typed_field("level", "number")];
        let filter = only_filter(filters_to_db(Some(&filters), None, &fields));
        assert_eq!(filter.op, DbFilterOp::In);
        assert_eq!(filter.kind, FieldKind::Number);
        match &filter.value {
            DbFilterValue::List(items) => assert_eq!(items, &["1".to_owned(), "2".to_owned()]),
            DbFilterValue::Text(_) | DbFilterValue::Number(_) | DbFilterValue::Bool(_) | DbFilterValue::None => {
                panic!("expected a list of numeric text items")
            }
        }
    }

    #[test]
    fn filters_to_db_builds_a_ref_table_in_subquery() {
        let claims = FakeClaims(HashMap::from([("id", json!("user-1"))]));
        let filters = json!([{
            "field": "channel_id",
            "operator": "in",
            "claim": "id",
            "refTable": { "table": "memberships", "field": "channel_id", "claimField": "user_id" }
        }]);
        let fields = vec![typed_field("channel_id", "uuid")];
        let filter = only_filter(filters_to_db(Some(&filters), Some(&claims), &fields));
        assert_eq!(filter.op, DbFilterOp::In);
        assert!(matches!(&filter.value, DbFilterValue::Text(s) if s == "user-1"));
        let rt = filter.ref_table.expect("refTable must become a subquery");
        assert_eq!(rt.table, "memberships");
        assert_eq!(rt.field, "channel_id");
        assert_eq!(rt.claim_field, "user_id");
    }

    #[test]
    fn filters_to_db_accepts_claim_field_snake_case_alias() {
        let claims = FakeClaims(HashMap::from([("id", json!("user-1"))]));
        let filters = json!([{
            "field": "channel_id",
            "operator": "in",
            "claim": "id",
            "ref_table": { "table": "memberships", "field": "channel_id", "claim_field": "email" }
        }]);
        let fields = vec![typed_field("channel_id", "uuid")];
        let filter = only_filter(filters_to_db(Some(&filters), Some(&claims), &fields));
        assert_eq!(filter.ref_table.expect("ref_table").claim_field, "email");
    }

    #[test]
    fn filters_to_db_matches_none_when_ref_table_lacks_claim_field() {
        let claims = FakeClaims(HashMap::from([("id", json!("user-1"))]));
        let filters = json!([{
            "field": "channel_id",
            "operator": "in",
            "claim": "id",
            "refTable": { "table": "memberships", "field": "channel_id" }
        }]);
        let fields = vec![typed_field("channel_id", "uuid")];
        assert!(matches!(
            filters_to_db(Some(&filters), Some(&claims), &fields),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_matches_none_when_ref_table_pairs_with_eq() {
        let claims = FakeClaims(HashMap::from([("id", json!("user-1"))]));
        let filters = json!([{
            "field": "channel_id",
            "operator": "eq",
            "claim": "id",
            "refTable": { "table": "memberships", "field": "channel_id", "claimField": "user_id" }
        }]);
        let fields = vec![typed_field("channel_id", "uuid")];
        assert!(matches!(
            filters_to_db(Some(&filters), Some(&claims), &fields),
            DbFilterOutcome::MatchNone
        ));
    }

    #[test]
    fn filters_to_db_builds_an_or_group() {
        let claims = FakeClaims(HashMap::from([("id", json!("user-1"))]));
        let filters = json!([{
            "operator": "_or",
            "filters": [
                { "field": "owner_id", "operator": "eq", "claim": "id" },
                {
                    "field": "id",
                    "operator": "in",
                    "claim": "id",
                    "refTable": { "table": "memberships", "field": "list_id", "claimField": "user_id" }
                }
            ]
        }]);
        let fields = vec![typed_field("owner_id", "uuid")];
        let filter = only_filter(filters_to_db(Some(&filters), Some(&claims), &fields));
        let group = filter.or_group.expect("_or must become or_group");
        assert_eq!(group.len(), 2);
        assert_eq!(group[0].field, "owner_id");
        assert_eq!(group[0].op, DbFilterOp::Eq);
        assert_eq!(group[1].field, "id");
        assert!(group[1].ref_table.is_some());
        assert_eq!(group[1].column, Some(crate::db::DbColumn::Id));
    }

    #[test]
    fn filters_to_db_matches_none_on_nested_or() {
        let filters = json!([{
            "operator": "_or",
            "filters": [{
                "operator": "_or",
                "filters": [{ "field": "owner_id", "operator": "eq", "claim": "id" }]
            }]
        }]);
        let fields = vec![typed_field("owner_id", "uuid")];
        assert!(matches!(
            filters_to_db(Some(&filters), None, &fields),
            DbFilterOutcome::MatchNone
        ));
    }
}
