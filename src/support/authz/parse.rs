use serde_json::Value;

use crate::support::names;

use super::error::AuthzError;
use super::types::{Check, CompareOp, Expected, Filter, RefTable};

const KNOWN_CLAIM: &str = "id";

/// Stored in a permission's field list when every field on the resource is allowed.
///
/// `*` is not a valid identifier, so it cannot collide with a field name.
pub const ALL_FIELDS: &str = "*";

/// Whether `fields` grants every field on the resource rather than a named list.
pub fn grants_all_fields(fields: &[String]) -> bool {
    fields.iter().any(|field| field == ALL_FIELDS)
}

/// Parse a permission `fields` JSON array into field-name slugs.
///
/// A list that contains [`ALL_FIELDS`] collapses to that single entry.
pub fn parse_fields(fields: &Value) -> Result<Vec<String>, AuthzError> {
    let Value::Array(items) = fields else {
        return Err(AuthzError::FieldsNotArray);
    };

    let mut names = Vec::with_capacity(items.len());
    let mut all = false;

    for item in items {
        let name = item.as_str().ok_or(AuthzError::FieldsNotArray)?;

        if name == ALL_FIELDS {
            all = true;
            continue;
        }

        names::validate_identifier(name).map_err(|reason| AuthzError::InvalidFieldName {
            name: name.to_string(),
            reason: reason.to_ascii_lowercase(),
        })?;
        names.push(name.to_string());
    }

    if all {
        return Ok(vec![ALL_FIELDS.to_string()]);
    }

    Ok(names)
}

/// Parse a permission `filters` JSON array into typed filter clauses.
pub fn parse_filters(filters: &Value) -> Result<Vec<Filter>, AuthzError> {
    let Value::Array(items) = filters else {
        return Err(AuthzError::FiltersNotArray);
    };

    items.iter().map(|item| parse_filter(item, false)).collect()
}

/// Parse a permission `checks` JSON array into typed write checks.
pub fn parse_checks(checks: &Value) -> Result<Vec<Check>, AuthzError> {
    let Value::Array(items) = checks else {
        return Err(AuthzError::ChecksNotArray);
    };

    items.iter().map(parse_check).collect()
}

fn parse_filter(value: &Value, inside_or: bool) -> Result<Filter, AuthzError> {
    let Value::Object(object) = value else {
        return Err(AuthzError::FilterNotObject);
    };

    let operator = object.get("operator").and_then(Value::as_str).unwrap_or("eq");

    if operator == "_or" {
        if inside_or {
            return Err(AuthzError::NestedOr);
        }

        if object.contains_key("field")
            || object.contains_key("claim")
            || object.contains_key("value")
            || object.contains_key("refTable")
            || object.contains_key("ref_table")
        {
            return Err(AuthzError::OrGroupHasAtomKeys);
        }

        let Some(Value::Array(children)) = object.get("filters") else {
            return Err(AuthzError::OrGroupMissingFilters);
        };

        let parsed = children
            .iter()
            .map(|child| parse_filter(child, true))
            .collect::<Result<Vec<_>, _>>()?;

        return Ok(Filter::Or(parsed));
    }

    let field = object
        .get("field")
        .and_then(Value::as_str)
        .ok_or(AuthzError::FilterMissingField)?
        .to_string();
    let ref_table = parse_ref_table(object)?;

    match operator {
        "is_null" | "is_not_null" => {
            if object.contains_key("claim")
                || object.contains_key("value")
                || object.contains_key("values")
                || ref_table.is_some()
            {
                return Err(AuthzError::NullaryFilterHasRhs(operator.to_string()));
            }

            Ok(if operator == "is_null" {
                Filter::IsNull { field }
            } else {
                Filter::IsNotNull { field }
            })
        }
        "in" | "nin" => {
            if let Some(ref_table) = ref_table {
                let claim = object
                    .get("claim")
                    .and_then(Value::as_str)
                    .ok_or(AuthzError::InRefMissingClaim)?;
                validate_claim(claim)?;
                if object.contains_key("value") || object.contains_key("values") {
                    return Err(AuthzError::InRefHasValues);
                }

                let claim = claim.to_string();
                Ok(if operator == "in" {
                    Filter::InRef {
                        field,
                        claim,
                        ref_table,
                    }
                } else {
                    Filter::NinRef {
                        field,
                        claim,
                        ref_table,
                    }
                })
            } else {
                if object.contains_key("claim") {
                    return Err(AuthzError::InListHasClaim);
                }

                let values = list_values(object)?;
                Ok(if operator == "in" {
                    Filter::In { field, values }
                } else {
                    Filter::Nin { field, values }
                })
            }
        }
        other => {
            if ref_table.is_some() {
                return Err(AuthzError::CompareFilterHasRefTable(other.to_string()));
            }

            let op = other.parse::<CompareOp>()?;
            Ok(Filter::Compare {
                field,
                op,
                expected: parse_expected(object)?,
            })
        }
    }
}

fn parse_check(value: &Value) -> Result<Check, AuthzError> {
    let Value::Object(object) = value else {
        return Err(AuthzError::CheckNotObject);
    };

    if object.contains_key("refTable") || object.contains_key("ref_table") {
        return Err(AuthzError::CheckHasRefTable);
    }

    let field = object
        .get("field")
        .and_then(Value::as_str)
        .ok_or(AuthzError::CheckMissingField)?
        .to_string();

    let operator = object.get("operator").and_then(Value::as_str).unwrap_or("eq");

    match operator {
        "eq" => Ok(Check::Eq {
            field,
            expected: parse_expected(object)?,
        }),
        "in" => Ok(Check::In {
            field,
            values: list_values(object)?,
        }),
        other => Err(AuthzError::UnsupportedCheckOp(other.to_string())),
    }
}

fn parse_expected(object: &serde_json::Map<String, Value>) -> Result<Expected, AuthzError> {
    let has_claim = object.contains_key("claim");
    let has_value = object.contains_key("value");

    match (has_claim, has_value) {
        (true, false) => {
            let claim = object
                .get("claim")
                .and_then(Value::as_str)
                .ok_or(AuthzError::ClaimNotString)?;
            validate_claim(claim)?;
            Ok(Expected::Claim(claim.to_string()))
        }
        (false, true) => Ok(Expected::Literal(
            object.get("value").cloned().expect("value key present"),
        )),
        (true, true) => Err(AuthzError::ClaimAndValue),
        (false, false) => Err(AuthzError::MissingClaimOrValue),
    }
}

fn list_values(object: &serde_json::Map<String, Value>) -> Result<Vec<Value>, AuthzError> {
    if let Some(Value::Array(values)) = object.get("values") {
        if values.is_empty() {
            return Err(AuthzError::EmptyValues);
        }
        return Ok(values.clone());
    }

    if let Some(Value::Array(values)) = object.get("value") {
        if values.is_empty() {
            return Err(AuthzError::EmptyValues);
        }
        return Ok(values.clone());
    }

    Err(AuthzError::InMissingValues)
}

fn parse_ref_table(object: &serde_json::Map<String, Value>) -> Result<Option<RefTable>, AuthzError> {
    let Some(raw) = object.get("refTable").or_else(|| object.get("ref_table")) else {
        return Ok(None);
    };

    let Value::Object(ref_table) = raw else {
        return Err(AuthzError::RefTableNotObject);
    };

    let table = ref_table
        .get("table")
        .and_then(Value::as_str)
        .ok_or(AuthzError::RefTableMissingTable)?
        .to_string();
    let field = ref_table
        .get("field")
        .and_then(Value::as_str)
        .ok_or(AuthzError::RefTableMissingField)?
        .to_string();
    let claim_field = ref_table
        .get("claimField")
        .or_else(|| ref_table.get("claim_field"))
        .and_then(Value::as_str)
        .ok_or(AuthzError::RefTableMissingClaimField)?
        .to_string();

    if table.is_empty() || field.is_empty() || claim_field.is_empty() {
        return Err(AuthzError::RefTableEmptyKey);
    }

    Ok(Some(RefTable {
        table,
        field,
        claim_field,
    }))
}

fn validate_claim(claim: &str) -> Result<(), AuthzError> {
    if claim == KNOWN_CLAIM {
        Ok(())
    } else {
        Err(AuthzError::UnknownClaim(claim.to_string()))
    }
}
