//! Structured list query for `Client::list_filtered`.
//!
//! Handlers parse the user-facing `?field__op=value&_sort=...&_limit=...`
//! grammar against the field registry and build a `DbListQuery` out of
//! already-validated names, operators, and typed values. The db crate only
//! ever sees identifiers it can whitelist-check and binds every value as a
//! sqlx parameter — there's no path from raw user input into a SQL fragment.

use sqlx::{Postgres, QueryBuilder};

use crate::{Error, Record, Result, safe_table_name};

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

/// Whitelist check for any field name that we'll inline into a SQL
/// fragment like `data->>'name'`. Must start with a letter or underscore
/// and contain only alphanumerics and underscores. Anything else is
/// rejected as `Error::InvalidJsonKey` — the parser layer is supposed to
/// have already validated this against the field registry, so a failure
/// here means a bug, not user input.
pub(crate) fn is_safe_field_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `(data->>'name')` with the appropriate cast appended.
fn field_accessor(name: &str, kind: FieldKind) -> String {
    match kind {
        FieldKind::Text => format!("(data->>'{name}')"),
        FieldKind::Number => format!("(data->>'{name}')::numeric"),
        FieldKind::Boolean => format!("(data->>'{name}')::boolean"),
        FieldKind::Timestamp => format!("(data->>'{name}')::timestamptz"),
    }
}

/// SQL cast suffix applied to `text[]` bindings for `IN` / `NIN`.
const fn array_cast_for(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Text => "::text[]",
        FieldKind::Number => "::numeric[]",
        FieldKind::Boolean => "::boolean[]",
        FieldKind::Timestamp => "::timestamptz[]",
    }
}

/// Append one filter clause to the query under construction. Caller has
/// already validated that `filter.field` is a safe identifier.
fn push_filter(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter) {
    qb.push(" AND ");

    match filter.op {
        DbFilterOp::IsNull => {
            qb.push("NOT (data ? '").push(&filter.field).push("')");
            return;
        }
        DbFilterOp::IsNotNull => {
            qb.push("data ? '").push(&filter.field).push("'");
            return;
        }
        DbFilterOp::Eq
        | DbFilterOp::Neq
        | DbFilterOp::Gt
        | DbFilterOp::Gte
        | DbFilterOp::Lt
        | DbFilterOp::Lte
        | DbFilterOp::In
        | DbFilterOp::Nin
        | DbFilterOp::Like
        | DbFilterOp::ILike
        | DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith => {}
    }

    let accessor = field_accessor(&filter.field, filter.kind);
    qb.push(&accessor);

    match filter.op {
        DbFilterOp::Eq => {
            qb.push(" = ");
            push_scalar(qb, filter);
        }
        DbFilterOp::Neq => {
            qb.push(" <> ");
            push_scalar(qb, filter);
        }
        DbFilterOp::Gt => {
            qb.push(" > ");
            push_scalar(qb, filter);
        }
        DbFilterOp::Gte => {
            qb.push(" >= ");
            push_scalar(qb, filter);
        }
        DbFilterOp::Lt => {
            qb.push(" < ");
            push_scalar(qb, filter);
        }
        DbFilterOp::Lte => {
            qb.push(" <= ");
            push_scalar(qb, filter);
        }
        DbFilterOp::Like => {
            qb.push(" LIKE ");
            push_scalar(qb, filter);
        }
        DbFilterOp::ILike
        | DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith => {
            // The parser has already escaped `%`/`_`/`\` and wrapped the
            // value for the three semantic ops, so all four share the same
            // ILIKE arm.
            qb.push(" ILIKE ");
            push_scalar(qb, filter);
        }
        DbFilterOp::In => {
            qb.push(" = ANY(");
            push_list(qb, filter);
            qb.push(")");
        }
        DbFilterOp::Nin => {
            qb.push(" <> ALL(");
            push_list(qb, filter);
            qb.push(")");
        }
        DbFilterOp::IsNull | DbFilterOp::IsNotNull => {}
    }
}

fn push_scalar(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter) {
    match &filter.value {
        DbFilterValue::Text(s) => {
            qb.push_bind(s.clone());
        }
        DbFilterValue::Number(n) => {
            qb.push_bind(*n);
        }
        DbFilterValue::Bool(b) => {
            qb.push_bind(*b);
        }
        DbFilterValue::List(_) | DbFilterValue::None => {
            // Parser shouldn't produce this combination. Push a SQL fragment
            // that's syntactically valid but matches nothing, to keep the
            // statement well-formed if it ever does.
            qb.push("NULL");
        }
    }
}

fn push_list(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter) {
    let items = match &filter.value {
        DbFilterValue::List(v) => v.clone(),
        DbFilterValue::Text(_)
        | DbFilterValue::Number(_)
        | DbFilterValue::Bool(_)
        | DbFilterValue::None => Vec::new(),
    };
    qb.push_bind(items).push(array_cast_for(filter.kind));
}

fn push_sort(qb: &mut QueryBuilder<Postgres>, sort: &DbSort) {
    qb.push(field_accessor(&sort.field, sort.kind));
    match sort.direction {
        DbDirection::Asc => qb.push(" ASC NULLS LAST"),
        DbDirection::Desc => qb.push(" DESC NULLS LAST"),
    };
}

/// Build and execute the parameterized list query.
pub(crate) async fn run_list(
    pool: &sqlx::PgPool,
    table: &str,
    opts: &DbListQuery,
) -> Result<Vec<Record>> {
    let t = safe_table_name(table);

    for filter in &opts.filters {
        if !is_safe_field_name(&filter.field) {
            return Err(Error::InvalidJsonKey(filter.field.clone()));
        }
    }
    if let Some(s) = &opts.sort
        && !is_safe_field_name(&s.field)
    {
        return Err(Error::InvalidJsonKey(s.field.clone()));
    }

    let mut qb = QueryBuilder::<Postgres>::new(format!(
        r#"SELECT id, created_at, updated_at, deleted_at, data FROM "{t}" WHERE deleted_at IS NULL"#
    ));

    push_filters(&mut qb, &opts.filters);

    qb.push(" ORDER BY ");
    if let Some(sort) = &opts.sort {
        push_sort(&mut qb, sort);
    } else {
        qb.push("created_at DESC");
    }

    qb.push(" LIMIT ").push_bind(opts.limit);
    qb.push(" OFFSET ").push_bind(opts.offset);

    let rows = qb.build_query_as::<Record>().fetch_all(pool).await?;
    Ok(rows)
}

/// Count rows matching the filters in `opts`, ignoring `limit`/`offset`/`sort`.
/// Used to populate the `meta.total` field on JSON:API list responses so
/// callers can compute pagination state without a follow-up request.
pub(crate) async fn run_count(pool: &sqlx::PgPool, table: &str, opts: &DbListQuery) -> Result<i64> {
    let t = safe_table_name(table);

    for filter in &opts.filters {
        if !is_safe_field_name(&filter.field) {
            return Err(Error::InvalidJsonKey(filter.field.clone()));
        }
    }

    let mut qb = QueryBuilder::<Postgres>::new(format!(
        r#"SELECT COUNT(*) FROM "{t}" WHERE deleted_at IS NULL"#
    ));

    push_filters(&mut qb, &opts.filters);

    let (count,): (i64,) = qb.build_query_as().fetch_one(pool).await?;
    Ok(count)
}

fn push_filters(qb: &mut QueryBuilder<Postgres>, filters: &[DbFilter]) {
    for filter in filters {
        push_filter(qb, filter);
    }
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
