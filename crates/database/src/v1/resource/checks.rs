//! Enforces a permission's `checks`: values the server injects into a write
//! body, overwriting whatever the client sent, so a caller can't forge
//! ownership fields (`author_id`, `owner_id`, …) through create/update/import.
//!
//! An `eq` check with `claim` or `value` makes that field optional in the
//! client body: [`eq_check_fields`] names those keys so required validation
//! can skip them, then [`apply_checks`] stamps the claim/literal onto the
//! row (including when the client sent a different UUID).
//!
//! The `in` operator validates a client-written value against an allow-list
//! without injecting; omitted fields on PATCH are left alone so a retry
//! (`parse_status = pending`) can be permitted without resetting the field
//! on every unrelated update.

use std::collections::HashSet;

use kernel::validation::{ValidationErrors, Validator};
use serde_json::{Map, Value};

use super::filters;
use crate::v1::actor::Actor;

/// Field names covered by an `eq` check that carries `claim` or `value`.
///
/// Callers treat these as server-filled for required validation so omitting
/// them is not a 422; [`apply_checks`] still writes the injected value.
#[must_use]
pub(super) fn eq_check_fields(checks: Option<&Value>) -> HashSet<String> {
    let Some(array) = checks.and_then(Value::as_array) else {
        return HashSet::new();
    };
    let mut fields = HashSet::new();
    for entry in array {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(field) = obj.get("field").and_then(Value::as_str) else {
            continue;
        };
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        if operator != "eq" {
            continue;
        }
        let has_claim = obj.get("claim").and_then(Value::as_str).is_some();
        let has_value = obj.contains_key("value");
        if has_claim || has_value {
            fields.insert(field.to_owned());
        }
    }
    fields
}

/// Apply a permission's `checks` to a projected attribute map.
///
/// `written` names keys the client supplied on this request. Pass `None` on
/// create (every key in `projected` counts as written). On PATCH, pass the
/// keys from the partial body so `in` checks skip untouched fields while
/// `eq` checks still re-stamp ownership on every write.
///
/// A malformed check, an unresolvable claim (e.g. `id` for a service
/// account), or an unsupported operator fails the whole write closed rather
/// than silently skipping the check — that silent skip is exactly the bug
/// this guards against.
pub(super) fn apply_checks(
    projected: &mut Map<String, Value>,
    checks: Option<&Value>,
    actor: Option<&Actor>,
    written: Option<&HashSet<String>>,
) -> Result<(), ValidationErrors> {
    let Some(array) = checks.and_then(Value::as_array) else {
        return Ok(());
    };
    if array.is_empty() {
        return Ok(());
    }

    let mut v = Validator::new();
    for entry in array {
        let Some(obj) = entry.as_object() else {
            v.push("checks", "invalid_check", "permission check must be an object");
            continue;
        };
        let Some(field) = obj.get("field").and_then(Value::as_str) else {
            v.push("checks", "invalid_check", "permission check is missing `field`");
            continue;
        };
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        match operator {
            "eq" => apply_eq_check(&mut v, projected, field, obj, actor),
            "in" => apply_in_check(&mut v, projected, field, obj, written),
            other => v.push(field, "invalid_check", format!("unsupported check operator `{other}`")),
        }
    }
    v.finish()
}

fn field_was_written(field: &str, written: Option<&HashSet<String>>) -> bool {
    written.is_none_or(|set| set.contains(field))
}

fn apply_eq_check(
    v: &mut Validator,
    projected: &mut Map<String, Value>,
    field: &str,
    obj: &Map<String, Value>,
    actor: Option<&Actor>,
) {
    if let Some(claim) = obj.get("claim").and_then(Value::as_str) {
        match filters::resolve_claim(claim, actor) {
            Some(expected) => {
                projected.insert(field.to_owned(), expected);
            }
            None => v.push(field, "forbidden_value", "cannot be set for this identity"),
        }
        return;
    }
    if let Some(literal) = obj.get("value") {
        projected.insert(field.to_owned(), literal.clone());
        return;
    }
    v.push(field, "invalid_check", "permission check needs `claim` or `value`");
}

fn apply_in_check(
    v: &mut Validator,
    projected: &Map<String, Value>,
    field: &str,
    obj: &Map<String, Value>,
    written: Option<&HashSet<String>>,
) {
    if !field_was_written(field, written) {
        return;
    }
    let Some(allowed) = obj.get("values").and_then(Value::as_array).or_else(|| {
        obj.get("value").and_then(|v| match v {
            Value::Array(arr) => Some(arr),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => None,
        })
    }) else {
        v.push(field, "invalid_check", "permission check `in` needs a `values` array");
        return;
    };
    let Some(actual) = projected.get(field) else {
        return;
    };
    if allowed.iter().any(|candidate| candidate == actual) {
        return;
    }
    let list = allowed.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
    v.push(field, "forbidden_value", format!("must be one of: {list}"));
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::{Map, Value, json};
    use uuid::Uuid;

    use super::apply_checks;
    use crate::v1::actor::Actor;

    fn actor_with_id(id: Uuid) -> Actor {
        Actor {
            user_id: id,
            role: Some("user".to_owned()),
            label: "Test User".to_owned(),
        }
    }

    fn map(value: Value) -> Map<String, Value> {
        if let Value::Object(m) = value {
            m
        } else {
            panic!("expected an object literal");
        }
    }

    #[test]
    fn eq_check_fields_lists_claim_and_literal_targets() {
        let checks = json!([
            { "field": "author_id", "operator": "eq", "claim": "id" },
            { "field": "status", "operator": "eq", "value": "pending" },
            { "field": "parse_status", "operator": "in", "values": ["pending"] },
            { "field": "broken", "operator": "eq" },
            { "operator": "eq", "claim": "id" }
        ]);
        let fields = super::eq_check_fields(Some(&checks));
        assert!(fields.contains("author_id"));
        assert!(fields.contains("status"));
        assert!(!fields.contains("parse_status"), "in does not inject");
        assert!(!fields.contains("broken"), "eq without claim/value does not inject");
        assert_eq!(fields.len(), 2);
    }

    #[test]
    fn eq_claim_injects_when_the_client_omits_the_field() {
        let caller_id = Uuid::new_v4();
        let mut projected = map(json!({ "title": "hello" }));
        let checks = json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]);
        let actor = actor_with_id(caller_id);

        apply_checks(&mut projected, Some(&checks), Some(&actor), None).expect("claim resolves");

        assert_eq!(
            projected.get("author_id"),
            Some(&Value::String(caller_id.to_string())),
            "omitted eq-check fields must still be stamped"
        );
    }

    #[test]
    fn absent_checks_are_a_no_op() {
        let mut projected = map(json!({ "title": "hello" }));
        let before = projected.clone();
        apply_checks(&mut projected, None, None, None).expect("no checks means ok");
        assert_eq!(projected, before);
    }

    #[test]
    fn empty_checks_array_is_a_no_op() {
        let mut projected = map(json!({ "title": "hello" }));
        let before = projected.clone();
        let checks = json!([]);
        apply_checks(&mut projected, Some(&checks), None, None).expect("empty checks means ok");
        assert_eq!(projected, before);
    }

    #[test]
    fn eq_claim_overwrites_a_forged_client_value_with_the_callers_id() {
        let caller_id = Uuid::new_v4();
        let forged_id = Uuid::new_v4();
        let mut projected = map(json!({ "author_id": forged_id.to_string() }));
        let checks = json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]);
        let actor = actor_with_id(caller_id);

        apply_checks(&mut projected, Some(&checks), Some(&actor), None).expect("claim resolves");

        assert_eq!(
            projected.get("author_id"),
            Some(&Value::String(caller_id.to_string())),
            "the caller's own id must replace whatever the client sent"
        );
    }

    #[test]
    fn eq_literal_value_injects_the_constant() {
        let mut projected = map(json!({ "status": "published" }));
        let checks = json!([{ "field": "status", "operator": "eq", "value": "pending_review" }]);

        apply_checks(&mut projected, Some(&checks), None, None).expect("literal value applies");

        assert_eq!(
            projected.get("status"),
            Some(&Value::String("pending_review".to_owned()))
        );
    }

    #[test]
    fn unresolvable_claim_fails_the_write() {
        let mut projected = map(json!({ "author_id": "whatever" }));
        let checks = json!([{ "field": "author_id", "operator": "eq", "claim": "service_account_id" }]);
        let actor = actor_with_id(Uuid::new_v4());

        let err = apply_checks(&mut projected, Some(&checks), Some(&actor), None)
            .expect_err("an unknown claim must not satisfy a check");
        assert!(err.errors.iter().any(|e| e.field == "author_id"));
    }

    #[test]
    fn unsupported_operator_fails_closed() {
        let mut projected = map(json!({ "author_id": "whatever" }));
        let checks = json!([{ "field": "author_id", "operator": "gt", "value": "x" }]);

        let err = apply_checks(&mut projected, Some(&checks), None, None)
            .expect_err("unsupported check operators must not silently pass");
        assert!(err.errors.iter().any(|e| e.field == "author_id"));
    }

    #[test]
    fn malformed_entry_missing_field_fails_closed() {
        let mut projected = map(json!({}));
        let checks = json!([{ "operator": "eq", "value": "x" }]);

        apply_checks(&mut projected, Some(&checks), None, None).expect_err("a check missing `field` must fail closed");
    }

    #[test]
    fn eq_without_claim_or_value_fails_closed() {
        let mut projected = map(json!({ "author_id": "whatever" }));
        let checks = json!([{ "field": "author_id", "operator": "eq" }]);

        apply_checks(&mut projected, Some(&checks), None, None)
            .expect_err("eq with neither claim nor value must fail closed");
    }

    #[test]
    fn in_rejects_a_written_value_outside_the_allow_list() {
        let mut projected = map(json!({ "parse_status": "complete" }));
        let checks = json!([{
            "field": "parse_status",
            "operator": "in",
            "values": ["pending"]
        }]);

        let err = apply_checks(&mut projected, Some(&checks), None, None)
            .expect_err("complete must be rejected for the user role");
        assert!(err.errors.iter().any(|e| e.field == "parse_status"));
    }

    #[test]
    fn in_allows_pending_and_skips_untouched_fields_on_patch() {
        let mut projected = map(json!({ "parse_status": "complete", "favorite": true }));
        let checks = json!([{
            "field": "parse_status",
            "operator": "in",
            "values": ["pending"]
        }]);
        let written = HashSet::from(["favorite".to_owned()]);

        apply_checks(&mut projected, Some(&checks), None, Some(&written))
            .expect("untouched parse_status must not be re-validated");
        assert_eq!(
            projected.get("parse_status"),
            Some(&Value::String("complete".to_owned()))
        );
    }

    #[test]
    fn in_accepts_pending_when_the_client_writes_it() {
        let mut projected = map(json!({ "parse_status": "pending" }));
        let checks = json!([{
            "field": "parse_status",
            "operator": "in",
            "values": ["pending"]
        }]);
        let written = HashSet::from(["parse_status".to_owned()]);

        apply_checks(&mut projected, Some(&checks), None, Some(&written)).expect("pending ok");
    }
}
