//! Enforces a permission's `checks`: values the server injects into a write
//! body, overwriting whatever the client sent, so a caller can't forge
//! ownership fields (`author_id`, `owner_id`, …) through create/update/import.

use serde_json::{Map, Value};
use validation::{ValidationErrors, Validator};

use super::filters;
use crate::handlers::auth::principal::Principal;

/// Apply a permission's `checks` to a projected attribute map, overwriting
/// any client-supplied value for each checked field with the server-resolved
/// one. `None`, a non-array, or an empty array leaves `projected` untouched.
///
/// A malformed check, an unresolvable claim (e.g. `id` for a service
/// account), or an unsupported operator fails the whole write closed rather
/// than silently skipping the check — that silent skip is exactly the bug
/// this guards against.
pub(super) fn apply_checks(
    projected: &mut Map<String, Value>,
    checks: Option<&Value>,
    principal: Option<&Principal>,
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
            v.push(
                "checks",
                "invalid_check",
                "permission check must be an object",
            );
            continue;
        };
        let Some(field) = obj.get("field").and_then(Value::as_str) else {
            v.push(
                "checks",
                "invalid_check",
                "permission check is missing `field`",
            );
            continue;
        };
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        match operator {
            "eq" => apply_eq_check(&mut v, projected, field, obj, principal),
            other => v.push(
                field,
                "invalid_check",
                format!("unsupported check operator `{other}`"),
            ),
        }
    }
    v.finish()
}

fn apply_eq_check(
    v: &mut Validator,
    projected: &mut Map<String, Value>,
    field: &str,
    obj: &Map<String, Value>,
    principal: Option<&Principal>,
) {
    if let Some(claim) = obj.get("claim").and_then(Value::as_str) {
        match filters::resolve_claim(claim, principal) {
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
    v.push(
        field,
        "invalid_check",
        "permission check needs `claim` or `value`",
    );
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use db::auth::{ServiceAccountRow, UserRow};
    use serde_json::{Map, Value, json};
    use uuid::Uuid;

    use super::apply_checks;
    use crate::handlers::auth::principal::{KeyOwner, Principal};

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

    fn map(value: Value) -> Map<String, Value> {
        if let Value::Object(m) = value {
            m
        } else {
            panic!("expected an object literal");
        }
    }

    #[test]
    fn absent_checks_are_a_no_op() {
        let mut projected = map(json!({ "title": "hello" }));
        let before = projected.clone();
        apply_checks(&mut projected, None, None).expect("no checks means ok");
        assert_eq!(projected, before);
    }

    #[test]
    fn empty_checks_array_is_a_no_op() {
        let mut projected = map(json!({ "title": "hello" }));
        let before = projected.clone();
        let checks = json!([]);
        apply_checks(&mut projected, Some(&checks), None).expect("empty checks means ok");
        assert_eq!(projected, before);
    }

    #[test]
    fn eq_claim_overwrites_a_forged_client_value_with_the_callers_id() {
        let caller_id = Uuid::new_v4();
        let forged_id = Uuid::new_v4();
        let mut projected = map(json!({ "author_id": forged_id.to_string() }));
        let checks = json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]);
        let principal = principal_with_id(caller_id);

        apply_checks(&mut projected, Some(&checks), Some(&principal)).expect("claim resolves");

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

        apply_checks(&mut projected, Some(&checks), None).expect("literal value applies");

        assert_eq!(
            projected.get("status"),
            Some(&Value::String("pending_review".to_owned()))
        );
    }

    #[test]
    fn unresolvable_claim_fails_the_write() {
        let account_id = Uuid::new_v4();
        let mut projected = map(json!({ "author_id": "whatever" }));
        let checks = json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]);
        let principal = service_account_principal(account_id);

        let err = apply_checks(&mut projected, Some(&checks), Some(&principal))
            .expect_err("a service account can't satisfy claim `id`");
        assert!(err.errors.iter().any(|e| e.field == "author_id"));
    }

    #[test]
    fn unsupported_operator_fails_closed() {
        let mut projected = map(json!({ "author_id": "whatever" }));
        let checks = json!([{ "field": "author_id", "operator": "gt", "value": "x" }]);

        let err = apply_checks(&mut projected, Some(&checks), None)
            .expect_err("unsupported check operators must not silently pass");
        assert!(err.errors.iter().any(|e| e.field == "author_id"));
    }

    #[test]
    fn malformed_entry_missing_field_fails_closed() {
        let mut projected = map(json!({}));
        let checks = json!([{ "operator": "eq", "value": "x" }]);

        apply_checks(&mut projected, Some(&checks), None)
            .expect_err("a check missing `field` must fail closed");
    }

    #[test]
    fn eq_without_claim_or_value_fails_closed() {
        let mut projected = map(json!({ "author_id": "whatever" }));
        let checks = json!([{ "field": "author_id", "operator": "eq" }]);

        apply_checks(&mut projected, Some(&checks), None)
            .expect_err("eq with neither claim nor value must fail closed");
    }
}
