//! Structured list-query value types shared by the native server and the
//! Cloudflare Worker.
//!
//! Handlers parse the user-facing `?field__op=value&_sort=...&_limit=...`
//! grammar against the field registry and build a [`DbListQuery`] out of
//! already-validated names, operators, and typed values. These are pure data
//! types with no database or runtime dependency; the `db` crate turns them into
//! parameterized SQL.

/// How a field's JSONB value should be cast in SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// String / text / uuid / enum / relation — compared as text, no cast.
    Text,
    /// Number — cast to `numeric`.
    Number,
    /// Boolean — cast to `boolean`.
    Boolean,
    /// Timestamp / datetime — cast to `timestamptz`.
    Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbFilterOp {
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
    Like,
    ILike,
    /// Case-insensitive substring match. The parser escapes `%`/`_`/`\` in
    /// the user value and wraps it with `%…%`, so callers send literals
    /// (`?title__contains=foo`) and SQL wildcards never bleed in from the URL.
    Contains,
    /// Case-insensitive prefix match (`?title__starts_with=Foo` → ILIKE `Foo%`).
    StartsWith,
    /// Case-insensitive suffix match (`?title__ends_with=Ave` → ILIKE `%Ave`).
    EndsWith,
}

/// Value side of a filter. Lists are kept as strings; the SQL casts the
/// resulting `text[]` to the right element type so we don't need
/// per-element bindings.
#[derive(Debug, Clone)]
pub enum DbFilterValue {
    Text(String),
    Number(f64),
    Bool(bool),
    List(Vec<String>),
    /// `is_null` / `is_not_null` carry no payload.
    None,
}

#[derive(Debug, Clone)]
pub struct DbFilter {
    pub field: String,
    pub kind: FieldKind,
    pub op: DbFilterOp,
    pub value: DbFilterValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone)]
pub struct DbSort {
    pub field: String,
    pub kind: FieldKind,
    pub direction: DbDirection,
}

#[derive(Debug, Clone)]
pub struct DbListQuery {
    pub filters: Vec<DbFilter>,
    pub sort: Option<DbSort>,
    pub limit: i64,
    pub offset: i64,
}

impl Default for DbListQuery {
    fn default() -> Self {
        Self {
            filters: Vec::new(),
            sort: None,
            limit: 100,
            offset: 0,
        }
    }
}

/// Whitelist check for any field name that the `db` crate will inline into a
/// SQL fragment like `data->>'name'`. Must start with a letter or underscore
/// and contain only alphanumerics and underscores. Anything else is rejected —
/// the parser layer is supposed to have already validated this against the
/// field registry, so a failure downstream means a bug, not user input.
pub fn is_safe_field_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifier_safety() {
        assert!(is_safe_field_name("title"));
        assert!(is_safe_field_name("user_id"));
        assert!(is_safe_field_name("_internal"));
        assert!(!is_safe_field_name(""));
        assert!(!is_safe_field_name("1leading_digit"));
        assert!(!is_safe_field_name("with-dash"));
        assert!(!is_safe_field_name("with space"));
        assert!(!is_safe_field_name("quote'inside"));
    }
}
