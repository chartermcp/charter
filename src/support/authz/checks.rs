use serde_json::{Map, Value};

use super::error::ApplyChecksError;
use super::resolve::Claims;
use super::types::{Check, Expected};

/// Apply permission checks to a create/update attribute map.
///
/// - [`Check::Eq`] injects/overwrites the field from claim or literal.
/// - [`Check::In`] validates client-written values only (keys present in `written`).
pub fn apply_checks<S: AsRef<str>>(
    attributes: &mut Map<String, Value>,
    checks: &[Check],
    claims: &Claims,
    written: Option<&[S]>,
) -> Result<(), ApplyChecksError> {
    for check in checks {
        match check {
            Check::Eq { field, expected } => {
                let value = resolve_expected(expected, claims)?;
                attributes.insert(field.clone(), value);
            }
            Check::In { field, values } => {
                let should_check = match written {
                    Some(keys) => keys.iter().any(|key| key.as_ref() == field),
                    None => attributes.contains_key(field),
                };

                if !should_check {
                    continue;
                }

                let Some(current) = attributes.get(field) else {
                    continue;
                };

                if !values.iter().any(|allowed| allowed == current) {
                    return Err(ApplyChecksError::ForbiddenValue { field: field.clone() });
                }
            }
        }
    }

    Ok(())
}

fn resolve_expected(expected: &Expected, claims: &Claims) -> Result<Value, ApplyChecksError> {
    match expected {
        Expected::Literal(value) => Ok(value.clone()),
        Expected::Claim(claim) => claims
            .resolve(claim)
            .ok_or_else(|| ApplyChecksError::UnresolvedClaim(claim.clone())),
    }
}
