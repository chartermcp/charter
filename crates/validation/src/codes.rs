//! The `errors[].code` vocabulary shared by every plane.
//!
//! Each code is `lower_snake_case` and defined here once, so a response body
//! and the `charter.error.code` span tag alongside it can't drift apart. Codes
//! attached to a single input field or CSV row stay with the rule that
//! produces them; this module covers the document- and parameter-level ones.

/// A record, resource, route, or registry row the caller addressed is absent.
pub const NOT_FOUND: &str = "not_found";

/// The HTTP method maps to no action on this route.
pub const METHOD_NOT_ALLOWED: &str = "method_not_allowed";

/// The caller is known but not allowed to do this.
pub const FORBIDDEN: &str = "forbidden";

/// No usable credential was presented.
pub const UNAUTHENTICATED: &str = "unauthenticated";

/// Something failed inside the server; the cause is logged, never returned.
pub const INTERNAL_ERROR: &str = "internal_error";

/// `data.type` in the body disagrees with the resource in the path.
pub const TYPE_MISMATCH: &str = "type_mismatch";

/// A unique constraint already holds the submitted value.
pub const CONFLICT: &str = "conflict";

/// The row still has dependents, so the registry refuses to change or drop it.
pub const BOUND: &str = "bound";

/// A referenced record does not exist.
pub const FOREIGN_KEY_VIOLATION: &str = "foreign_key_violation";

/// A required value was absent, either from the body or from the stored row.
pub const MISSING_FIELD: &str = "missing_field";

/// A value the database's own check constraint refuses.
pub const CHECK_VIOLATION: &str = "check_violation";

/// A name inside Charter's reserved `metadata_` table namespace.
pub const RESERVED_PREFIX: &str = "reserved_prefix";

/// The write would leave a row outside the caller's own row scope.
pub const SCOPE_VIOLATION: &str = "scope_violation";

/// One or more input rules failed. Individual failures carry their own codes.
pub const VALIDATION_ERROR: &str = "validation_error";

/// `POST` carried a client-chosen `data.id`/`data.lid`, which Charter assigns.
pub const CLIENT_GENERATED_ID_UNSUPPORTED: &str = "client_generated_id_unsupported";

/// The request was malformed in a way no single field explains.
pub const BAD_REQUEST: &str = "bad_request";

/// The body isn't parseable JSON.
pub const INVALID_JSON: &str = "invalid_json";

/// Sign-in was refused. Deliberately undifferentiated.
pub const INVALID_CREDENTIALS: &str = "invalid_credentials";

/// The session is gone or past its expiry.
pub const SESSION_EXPIRED: &str = "session_expired";

/// Brute-force protection tripped; `Retry-After` says when to come back.
pub const RATE_LIMITED: &str = "rate_limited";

/// `?action=` on the import endpoint is missing or not a known action.
pub const INVALID_ACTION: &str = "invalid_action";

/// The import request carried no CSV body.
pub const MISSING_FILE: &str = "missing_file";

/// The uploaded CSV could not be parsed.
pub const INVALID_CSV: &str = "invalid_csv";

/// The uploaded CSV has a header but no data rows.
pub const EMPTY_CSV: &str = "empty_csv";

/// The uploaded CSV has more rows than one import accepts.
pub const TOO_MANY_ROWS: &str = "too_many_rows";

/// An `?include=` path isn't a readable relation, or is nested too deep.
pub const INVALID_INCLUDE: &str = "invalid_include";

/// A query parameter this endpoint doesn't define.
pub const INVALID_QUERY_PARAM: &str = "invalid_query_param";

/// A query parameter whose value won't deserialize into its declared type.
pub const INVALID_QUERY_PARAMETER: &str = "invalid_query_parameter";

/// A query parameter value of the right shape but outside the allowed set.
pub const INVALID_VALUE: &str = "invalid_value";

/// `_limit` is below one.
pub const LIMIT_OUT_OF_RANGE: &str = "limit_out_of_range";

/// `_offset` is past the deepest page the server will scan to.
pub const OFFSET_OUT_OF_RANGE: &str = "offset_out_of_range";

/// The named field isn't a readable attribute of the resource.
pub const UNKNOWN_FIELD: &str = "unknown_field";

/// The field is readable but not marked `sortable`.
pub const FIELD_NOT_SORTABLE: &str = "field_not_sortable";

/// The field is readable but not marked `searchable`.
pub const FIELD_NOT_SEARCHABLE: &str = "field_not_searchable";

/// The `field__op` suffix isn't a supported comparison operator.
pub const UNKNOWN_OPERATOR: &str = "unknown_operator";

/// The field's declared type is outside this build's vocabulary, so there's no
/// safe way to compare it.
pub const UNKNOWN_FIELD_TYPE: &str = "unknown_field_type";

/// Every code above, for tests that assert the vocabulary is complete and
/// consistently cased.
pub const ALL: &[&str] = &[
    NOT_FOUND,
    METHOD_NOT_ALLOWED,
    FORBIDDEN,
    UNAUTHENTICATED,
    INTERNAL_ERROR,
    TYPE_MISMATCH,
    CONFLICT,
    BOUND,
    FOREIGN_KEY_VIOLATION,
    MISSING_FIELD,
    CHECK_VIOLATION,
    RESERVED_PREFIX,
    SCOPE_VIOLATION,
    VALIDATION_ERROR,
    CLIENT_GENERATED_ID_UNSUPPORTED,
    BAD_REQUEST,
    INVALID_JSON,
    INVALID_CREDENTIALS,
    SESSION_EXPIRED,
    RATE_LIMITED,
    INVALID_ACTION,
    MISSING_FILE,
    INVALID_CSV,
    EMPTY_CSV,
    TOO_MANY_ROWS,
    INVALID_INCLUDE,
    INVALID_QUERY_PARAM,
    INVALID_QUERY_PARAMETER,
    INVALID_VALUE,
    LIMIT_OUT_OF_RANGE,
    OFFSET_OUT_OF_RANGE,
    UNKNOWN_FIELD,
    FIELD_NOT_SORTABLE,
    FIELD_NOT_SEARCHABLE,
    UNKNOWN_OPERATOR,
    UNKNOWN_FIELD_TYPE,
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::ALL;

    #[test]
    fn every_code_is_lower_snake_case() {
        for code in ALL {
            assert!(
                code.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{code} is not lower_snake_case"
            );
        }
    }

    #[test]
    fn every_code_is_non_empty() {
        for code in ALL {
            assert!(!code.is_empty(), "the vocabulary contains an empty code");
        }
    }

    #[test]
    fn no_code_is_listed_twice() {
        let unique: HashSet<&&str> = ALL.iter().collect();
        assert_eq!(unique.len(), ALL.len(), "duplicate code in the vocabulary");
    }
}
