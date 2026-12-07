//! Structured list-query value types, built by handlers from the
//! `?field__op=value&_sort=...&_limit=...` grammar and turned into
//! parameterized SQL by [`crate::db::query`].

use uuid::Uuid;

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

impl From<kernel::types::SqlKind> for FieldKind {
    fn from(kind: kernel::types::SqlKind) -> Self {
        match kind {
            kernel::types::SqlKind::Text => Self::Text,
            kernel::types::SqlKind::Number => Self::Number,
            kernel::types::SqlKind::Boolean => Self::Boolean,
            kernel::types::SqlKind::Timestamp => Self::Timestamp,
        }
    }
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
    /// Case-insensitive substring match. Parser escapes `%`/`_`/`\` and wraps
    /// with `%…%`, so SQL wildcards never bleed in from the URL.
    Contains,
    /// Case-insensitive prefix match (`?title__starts_with=Foo` → ILIKE `Foo%`).
    StartsWith,
    /// Case-insensitive suffix match (`?title__ends_with=Ave` → ILIKE `%Ave`).
    EndsWith,
}

impl DbFilterOp {
    /// Operators available on every field, regardless of type or `searchable`.
    /// Mirrors `parse_op`'s non-text-search arms in `crates/http/src/http/list_query.rs`.
    pub const BASE: &'static [&'static str] = &[
        "eq",
        "neq",
        "gt",
        "gte",
        "lt",
        "lte",
        "in",
        "nin",
        "is_null",
        "is_not_null",
    ];

    /// Pattern-match operators unlocked only for `searchable` string/text fields.
    /// Mirrors `is_text_search_op` in `crates/http/src/http/list_query.rs`.
    pub const TEXT_EXTRAS: &'static [&'static str] = &["like", "ilike", "contains", "starts_with", "ends_with"];

    /// Every operator, `BASE` followed by `TEXT_EXTRAS`, in canonical display
    /// order. Single source of truth consumed by `openapi::spec::operators_for`
    /// and `docs::build::OP_ORDER`; see the `tests` module for the exhaustiveness
    /// check that keeps this in sync with the enum.
    pub const ALL: &'static [&'static str] = &[
        "eq",
        "neq",
        "gt",
        "gte",
        "lt",
        "lte",
        "in",
        "nin",
        "is_null",
        "is_not_null",
        "like",
        "ilike",
        "contains",
        "starts_with",
        "ends_with",
    ];

    /// Whether this operator matches a text pattern (`LIKE`/`ILIKE`), which
    /// only ever compares the field's text form.
    #[must_use]
    pub const fn is_pattern(self) -> bool {
        matches!(
            self,
            Self::Like | Self::ILike | Self::Contains | Self::StartsWith | Self::EndsWith
        )
    }

    /// The wire name for this operator (the `__op` suffix in `field__op`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Neq => "neq",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::In => "in",
            Self::Nin => "nin",
            Self::IsNull => "is_null",
            Self::IsNotNull => "is_not_null",
            Self::Like => "like",
            Self::ILike => "ilike",
            Self::Contains => "contains",
            Self::StartsWith => "starts_with",
            Self::EndsWith => "ends_with",
        }
    }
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

/// Real table column used instead of `data->>'field'` for system timestamps
/// and the primary key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbColumn {
    Id,
    CreatedAt,
    UpdatedAt,
}

impl DbColumn {
    /// Parse a system column name, or `None` when the name is an ordinary
    /// JSON attribute.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "id" => Some(Self::Id),
            "created_at" => Some(Self::CreatedAt),
            "updated_at" => Some(Self::UpdatedAt),
            _ => None,
        }
    }

    /// SQL identifier for this column (never interpolated from user input).
    #[must_use]
    pub const fn sql_name(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::CreatedAt => "created_at",
            Self::UpdatedAt => "updated_at",
        }
    }

    /// How the column compares in filters and sorts.
    #[must_use]
    pub const fn kind(self) -> FieldKind {
        match self {
            Self::Id => FieldKind::Text,
            Self::CreatedAt | Self::UpdatedAt => FieldKind::Timestamp,
        }
    }
}

/// Many-to-many (or one-to-many) membership predicate: match parent rows that
/// have related ids stored in a junction / child table rather than in `data`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbRelationMembership {
    /// Junction table (`rel_a__b`) or child resource table for one-to-many.
    pub table: String,
    /// JSON key on the membership row pointing at the parent id.
    pub source_key: String,
    /// JSON key on the membership row pointing at the related id. `None` for
    /// one-to-many, where the related id is the child row's `id` column.
    pub target_key: Option<String>,
}

/// Related-table `IN`/`NIN` subquery from a permission `refTable`.
///
/// Renders as `field IN (SELECT ref.field FROM ref.table WHERE ref.claim_field
/// = <resolved claim>)` for membership checks (for example channels via
/// `memberships`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbRefTableSubquery {
    /// Related resource / data table name (already identifier-safe).
    pub table: String,
    /// JSON key selected from the related row (`SELECT data->>'field'`).
    pub field: String,
    /// JSON key on the related row compared to the resolved claim value.
    pub claim_field: String,
}

#[derive(Debug, Clone)]
pub struct DbFilter {
    pub field: String,
    pub kind: FieldKind,
    pub op: DbFilterOp,
    pub value: DbFilterValue,
    /// When set, compare against this real column instead of `data`.
    pub column: Option<DbColumn>,
    /// When set, evaluate membership via a related table (virtual relations).
    pub relation: Option<DbRelationMembership>,
    /// When set with `In`/`Nin`, compare against a related-table subquery
    /// instead of a bound list (`permission` `refTable`).
    pub ref_table: Option<DbRefTableSubquery>,
    /// When set, this entry is an `_or` group: the sibling filters are OR'd
    /// and the outer `field`/`op`/`value` are unused placeholders.
    pub or_group: Option<Vec<Self>>,
}

impl DbFilter {
    /// Filter against a JSON `data` key (the common case).
    #[must_use]
    pub fn data(field: impl Into<String>, kind: FieldKind, op: DbFilterOp, value: DbFilterValue) -> Self {
        Self {
            field: field.into(),
            kind,
            op,
            value,
            column: None,
            relation: None,
            ref_table: None,
            or_group: None,
        }
    }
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
    /// When set, sort by this real column instead of `data->>'field'`.
    pub column: Option<DbColumn>,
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

/// One `LEFT JOIN` folded into a [`DbRead`].
#[derive(Debug, Clone)]
pub struct DbInclude {
    /// SQL alias (`i0`, `i1`, …).
    pub alias: String,
    /// Target resource table.
    pub table: String,
    /// Alias of the row that holds the foreign key. [`Self::ROOT_PARENT`] for
    /// the resource being read.
    pub parent: String,
    /// JSON key on `parent` storing the foreign key.
    pub fk_field: String,
    /// Row-scope predicates on the joined table. Ignored when `blocked`.
    pub filters: Vec<DbFilter>,
    /// Scope matches nothing; the join predicate is never true.
    pub blocked: bool,
    /// JSON keys kept from the joined row.
    pub fields: Vec<String>,
}

impl DbInclude {
    /// Alias of the resource row a read starts from.
    pub const ROOT_PARENT: &'static str = "p";
}

/// A resource list or show, rendered as one statement.
#[derive(Debug, Clone)]
pub struct DbRead {
    pub filters: Vec<DbFilter>,
    pub sort: Option<DbSort>,
    pub limit: i64,
    pub offset: i64,
    /// JSON keys kept on the parent row.
    pub fields: Vec<String>,
    pub includes: Vec<DbInclude>,
    /// Set for show. A list leaves this empty.
    pub id: Option<Uuid>,
    /// A list computes `total` in the same statement. Show does not.
    pub with_total: bool,
}

/// True when `name` is safe to inline into SQL as a JSON key / identifier.
///
/// Must start with a letter or underscore, then alphanumerics or underscores.
/// A failure here is usually a bug upstream — the parser should already have
/// validated against the field registry.
#[must_use]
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

/// Longest raw `like`/`ilike` pattern accepted from a caller. `like`/`ilike`
/// pass the pattern straight to Postgres (see [`validate_like_pattern`]), so
/// this bounds the SQL engine's per-row matching cost.
pub const MAX_LIKE_PATTERN_LEN: usize = 200;

/// Most `%`/`_` wildcard characters allowed in a single `like`/`ilike`
/// pattern. A dense run of wildcards is the shape of a pattern-matching
/// denial-of-service rather than a real search term.
pub const MAX_LIKE_WILDCARDS: usize = 10;

/// Reject `like`/`ilike` patterns that are pathologically long or wildcard-dense.
///
/// Callers still own the raw SQL pattern syntax for backward compatibility
/// (unlike `contains`/`starts_with`/`ends_with`, which escape wildcards via
/// [`escape_like_pattern`]), so this is the only guard against a runaway pattern.
///
/// # Errors
///
/// Returns `Err` with a human-readable reason when either cap is exceeded.
pub fn validate_like_pattern(raw: &str) -> Result<(), String> {
    let len = raw.chars().count();
    if len > MAX_LIKE_PATTERN_LEN {
        return Err(format!(
            "like/ilike pattern must be at most {MAX_LIKE_PATTERN_LEN} characters (got {len})"
        ));
    }
    let wildcards = raw.chars().filter(|c| matches!(c, '%' | '_')).count();
    if wildcards > MAX_LIKE_WILDCARDS {
        return Err(format!(
            "like/ilike pattern must contain at most {MAX_LIKE_WILDCARDS} wildcard \
            characters (%, _) (got {wildcards})"
        ));
    }
    Ok(())
}

/// Escape LIKE/ILIKE wildcards (`%`, `_`, `\`) so a caller-supplied value is
/// treated as a literal substring under `ESCAPE '\'` on Postgres.
///
/// Shared by the HTTP and MCP filter parsers — this SQL-injection-adjacent
/// logic has exactly one home.
#[must_use]
pub fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Whether `raw` is a date or timestamp Postgres will accept as `timestamptz`.
///
/// Shared so the query grammar and the permission row filters agree on what a
/// timestamp literal is: a value only one of them accepts is either a 500 or a
/// silently wrong row set.
#[must_use]
pub fn is_timestamp_literal(raw: &str) -> bool {
    let raw = raw.trim();
    chrono::DateTime::parse_from_rfc3339(raw).is_ok()
        || chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f").is_ok()
        || chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S%.f").is_ok()
        || chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_timestamp_literals_postgres_accepts() {
        for raw in [
            "2024-06-01",
            "2024-06-01T09:30:00Z",
            "2024-06-01T09:30:00.250+02:00",
            "2024-06-01 09:30:00",
            "  2024-06-01  ",
        ] {
            assert!(is_timestamp_literal(raw), "{raw} should be accepted");
        }
    }

    #[test]
    fn rejects_values_a_timestamptz_cast_would_refuse() {
        for raw in ["", "12:34:56", "yesterday", "2024-13-01", "1717200000"] {
            assert!(!is_timestamp_literal(raw), "{raw} should be rejected");
        }
    }

    #[test]
    fn only_the_pattern_operators_are_pattern_operators() {
        for op in [
            DbFilterOp::Like,
            DbFilterOp::ILike,
            DbFilterOp::Contains,
            DbFilterOp::StartsWith,
            DbFilterOp::EndsWith,
        ] {
            assert!(op.is_pattern(), "{} is a pattern op", op.as_str());
        }
        for op in [
            DbFilterOp::Eq,
            DbFilterOp::Neq,
            DbFilterOp::Gt,
            DbFilterOp::Gte,
            DbFilterOp::Lt,
            DbFilterOp::Lte,
            DbFilterOp::In,
            DbFilterOp::Nin,
            DbFilterOp::IsNull,
            DbFilterOp::IsNotNull,
        ] {
            assert!(!op.is_pattern(), "{} is not a pattern op", op.as_str());
        }
    }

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

    #[test]
    fn escapes_percent_underscore_and_backslash() {
        assert_eq!(escape_like_pattern("100%_off"), r"100\%\_off");
        assert_eq!(escape_like_pattern(r"back\slash"), r"back\\slash");
        assert_eq!(escape_like_pattern("plain"), "plain");
        assert_eq!(escape_like_pattern(""), "");
    }

    #[test]
    fn accepts_a_reasonable_like_pattern() {
        assert!(validate_like_pattern("%foo%").is_ok());
        assert!(validate_like_pattern("").is_ok());
    }

    #[test]
    fn rejects_like_pattern_over_max_length() {
        let raw = "a".repeat(MAX_LIKE_PATTERN_LEN + 1);
        let err = validate_like_pattern(&raw).expect_err("over-length pattern must be rejected");
        assert!(err.contains("characters"), "{err}");
    }

    #[test]
    fn rejects_wildcard_dense_like_pattern() {
        let raw = "%".repeat(MAX_LIKE_WILDCARDS + 1);
        let err = validate_like_pattern(&raw).expect_err("wildcard-dense pattern must be rejected");
        assert!(err.contains("wildcard"), "{err}");
    }

    #[test]
    fn accepts_like_pattern_at_exactly_the_wildcard_cap() {
        let raw = "%".repeat(MAX_LIKE_WILDCARDS);
        assert!(validate_like_pattern(&raw).is_ok());
    }

    /// Wire name for each variant, independently re-typed (not delegating to
    /// `as_str`) so a missing match arm fails to compile if a variant is added.
    const fn wire_name(op: DbFilterOp) -> &'static str {
        match op {
            DbFilterOp::Eq => "eq",
            DbFilterOp::Neq => "neq",
            DbFilterOp::Gt => "gt",
            DbFilterOp::Gte => "gte",
            DbFilterOp::Lt => "lt",
            DbFilterOp::Lte => "lte",
            DbFilterOp::In => "in",
            DbFilterOp::Nin => "nin",
            DbFilterOp::IsNull => "is_null",
            DbFilterOp::IsNotNull => "is_not_null",
            DbFilterOp::Like => "like",
            DbFilterOp::ILike => "ilike",
            DbFilterOp::Contains => "contains",
            DbFilterOp::StartsWith => "starts_with",
            DbFilterOp::EndsWith => "ends_with",
        }
    }

    /// Declaration-order list of every variant, used to verify against `DbFilterOp::ALL`.
    const ALL_VARIANTS: [DbFilterOp; 15] = [
        DbFilterOp::Eq,
        DbFilterOp::Neq,
        DbFilterOp::Gt,
        DbFilterOp::Gte,
        DbFilterOp::Lt,
        DbFilterOp::Lte,
        DbFilterOp::In,
        DbFilterOp::Nin,
        DbFilterOp::IsNull,
        DbFilterOp::IsNotNull,
        DbFilterOp::Like,
        DbFilterOp::ILike,
        DbFilterOp::Contains,
        DbFilterOp::StartsWith,
        DbFilterOp::EndsWith,
    ];

    #[test]
    fn all_matches_every_variant_in_declaration_order() {
        let expected: Vec<&'static str> = ALL_VARIANTS.iter().copied().map(wire_name).collect();
        assert_eq!(DbFilterOp::ALL, expected.as_slice());
    }

    #[test]
    fn as_str_agrees_with_the_independent_match() {
        for op in ALL_VARIANTS {
            assert_eq!(op.as_str(), wire_name(op));
        }
    }

    #[test]
    fn base_plus_text_extras_equals_all() {
        let combined: Vec<&'static str> = DbFilterOp::BASE
            .iter()
            .chain(DbFilterOp::TEXT_EXTRAS)
            .copied()
            .collect();
        assert_eq!(combined, DbFilterOp::ALL);
    }
}
