use thiserror::Error;

/// Failures while parsing or evaluating permission fields, filters, and checks.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AuthzError {
    #[error("fields must be a JSON array of strings")]
    FieldsNotArray,

    #[error("filters must be a JSON array")]
    FiltersNotArray,

    #[error("checks must be a JSON array")]
    ChecksNotArray,

    #[error("each filter must be a JSON object")]
    FilterNotObject,

    #[error("each check must be a JSON object")]
    CheckNotObject,

    #[error("nested `_or` filter groups are not allowed")]
    NestedOr,

    #[error("`_or` groups must not set field, claim, value, or refTable")]
    OrGroupHasAtomKeys,

    #[error("`_or` groups require a `filters` array")]
    OrGroupMissingFilters,

    #[error("filter requires `field`")]
    FilterMissingField,

    #[error("check requires `field`")]
    CheckMissingField,

    #[error("unsupported filter operator `{0}`")]
    UnsupportedFilterOp(String),

    #[error("unsupported check operator `{0}`")]
    UnsupportedCheckOp(String),

    #[error("`{0}` filters must not set claim, value, values, or refTable")]
    NullaryFilterHasRhs(String),

    #[error("`{0}` filters do not support refTable")]
    CompareFilterHasRefTable(String),

    #[error("`in`/`nin` with refTable requires `claim`")]
    InRefMissingClaim,

    #[error("`in`/`nin` with refTable must not set value or values")]
    InRefHasValues,

    #[error("`in`/`nin` without refTable must not set claim")]
    InListHasClaim,

    #[error("`in` requires a `values` (or `value`) array")]
    InMissingValues,

    #[error("`values` must not be empty")]
    EmptyValues,

    #[error("set either `claim` or `value`, not both")]
    ClaimAndValue,

    #[error("expected `claim` or `value`")]
    MissingClaimOrValue,

    #[error("`claim` must be a string")]
    ClaimNotString,

    #[error("unknown claim `{0}`")]
    UnknownClaim(String),

    #[error("checks do not support refTable")]
    CheckHasRefTable,

    #[error("`refTable` must be an object")]
    RefTableNotObject,

    #[error("`refTable.table` is required")]
    RefTableMissingTable,

    #[error("`refTable.field` is required")]
    RefTableMissingField,

    #[error("`refTable.claimField` is required")]
    RefTableMissingClaimField,

    #[error("`refTable` keys must be non-empty")]
    RefTableEmptyKey,

    #[error("unknown action `{0}`; expected create, read, update, or delete")]
    UnknownAction(String),

    #[error("invalid field name `{name}`: {reason}")]
    InvalidFieldName { name: String, reason: String },
}

/// Failures while applying write checks to a create/update payload.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ApplyChecksError {
    #[error("cannot resolve claim `{0}`")]
    UnresolvedClaim(String),

    #[error("value for `{field}` is not allowed by permission checks")]
    ForbiddenValue { field: String },
}
