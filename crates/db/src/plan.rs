//! Query planner for the `cloudflare` (tokio-postgres) backend.
//!
//! Emits the same `list`/`count` SQL as the sqlx `query` builder, but with
//! explicit positional `$1..$n` placeholders and an ordered, typed parameter
//! vector that tokio-postgres binds. The operator→SQL mapping, field casts, and
//! the `is_safe_field_name` guard are kept byte-for-byte in step with
//! `query.rs`; the two builders should converge later (test-backed, separately).
//! Only the user-validated identifiers are interpolated — every value is bound.

use tokio_postgres::types::ToSql;

use shared::query::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
    is_safe_field_name,
};

use crate::{DatabaseError, DatabaseResult, safe_table_name};

/// A value bound positionally into a planned statement.
pub(crate) enum PlannedParam {
    Text(String),
    Number(f64),
    Bool(bool),
    TextList(Vec<String>),
    I64(i64),
}

impl PlannedParam {
    /// Borrow the inner value as a tokio-postgres bind parameter.
    pub(crate) fn as_to_sql(&self) -> &(dyn ToSql + Sync) {
        match self {
            Self::Text(s) => s,
            Self::Number(n) => n,
            Self::Bool(b) => b,
            Self::TextList(v) => v,
            Self::I64(n) => n,
        }
    }
}

/// A planned statement: SQL with `$1..$n` placeholders and its ordered params.
pub(crate) struct Planned {
    pub sql: String,
    pub params: Vec<PlannedParam>,
}

impl Planned {
    /// Bind every param as `&[&(dyn ToSql + Sync)]` for `client.query`/`execute`.
    pub(crate) fn param_refs(&self) -> Vec<&(dyn ToSql + Sync)> {
        self.params.iter().map(PlannedParam::as_to_sql).collect()
    }
}

struct Builder {
    sql: String,
    params: Vec<PlannedParam>,
}

impl Builder {
    const fn new(sql: String) -> Self {
        Self {
            sql,
            params: Vec::new(),
        }
    }

    /// Record a param and return its `$n` placeholder.
    fn bind(&mut self, param: PlannedParam) -> String {
        self.params.push(param);
        format!("${}", self.params.len())
    }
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

/// Append one filter clause. Caller has already validated `filter.field`.
fn push_filter(b: &mut Builder, filter: &DbFilter) {
    b.sql.push_str(" AND ");

    match filter.op {
        DbFilterOp::IsNull => {
            b.sql.push_str("NOT (data ? '");
            b.sql.push_str(&filter.field);
            b.sql.push_str("')");
            return;
        }
        DbFilterOp::IsNotNull => {
            b.sql.push_str("data ? '");
            b.sql.push_str(&filter.field);
            b.sql.push('\'');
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

    b.sql.push_str(&field_accessor(&filter.field, filter.kind));

    match filter.op {
        DbFilterOp::Eq => push_scalar(b, filter, " = "),
        DbFilterOp::Neq => push_scalar(b, filter, " <> "),
        DbFilterOp::Gt => push_scalar(b, filter, " > "),
        DbFilterOp::Gte => push_scalar(b, filter, " >= "),
        DbFilterOp::Lt => push_scalar(b, filter, " < "),
        DbFilterOp::Lte => push_scalar(b, filter, " <= "),
        DbFilterOp::Like => push_scalar(b, filter, " LIKE "),
        // The parser has already escaped/wrapped the value for the three
        // semantic ops, so all four share the same ILIKE arm.
        DbFilterOp::ILike
        | DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith => {
            push_scalar(b, filter, " ILIKE ");
        }
        DbFilterOp::In => {
            b.sql.push_str(" = ANY(");
            push_list(b, filter);
            b.sql.push(')');
        }
        DbFilterOp::Nin => {
            b.sql.push_str(" <> ALL(");
            push_list(b, filter);
            b.sql.push(')');
        }
        DbFilterOp::IsNull | DbFilterOp::IsNotNull => {}
    }
}

fn push_scalar(b: &mut Builder, filter: &DbFilter, op: &str) {
    b.sql.push_str(op);
    let placeholder = match &filter.value {
        DbFilterValue::Text(s) => b.bind(PlannedParam::Text(s.clone())),
        DbFilterValue::Number(n) => b.bind(PlannedParam::Number(*n)),
        DbFilterValue::Bool(v) => b.bind(PlannedParam::Bool(*v)),
        DbFilterValue::List(_) | DbFilterValue::None => {
            // Parser shouldn't produce this combination. Emit a well-formed
            // fragment that matches nothing, mirroring the sqlx builder.
            b.sql.push_str("NULL");
            return;
        }
    };
    b.sql.push_str(&placeholder);
}

fn push_list(b: &mut Builder, filter: &DbFilter) {
    let items = match &filter.value {
        DbFilterValue::List(v) => v.clone(),
        DbFilterValue::Text(_)
        | DbFilterValue::Number(_)
        | DbFilterValue::Bool(_)
        | DbFilterValue::None => Vec::new(),
    };
    let placeholder = b.bind(PlannedParam::TextList(items));
    b.sql.push_str(&placeholder);
    b.sql.push_str(array_cast_for(filter.kind));
}

fn push_sort(b: &mut Builder, sort: &DbSort) {
    b.sql.push_str(&field_accessor(&sort.field, sort.kind));
    match sort.direction {
        DbDirection::Asc => b.sql.push_str(" ASC NULLS LAST"),
        DbDirection::Desc => b.sql.push_str(" DESC NULLS LAST"),
    }
}

/// Reject any field name that isn't a safe identifier before it reaches SQL.
fn check_field(field: &str) -> DatabaseResult<()> {
    if is_safe_field_name(field) {
        Ok(())
    } else {
        Err(DatabaseError::InvalidJsonKey(field.to_owned()))
    }
}

/// Plan the parameterized list query (filters + sort + limit/offset).
pub(crate) fn plan_list(table: &str, opts: &DbListQuery) -> DatabaseResult<Planned> {
    for filter in &opts.filters {
        check_field(&filter.field)?;
    }
    if let Some(s) = &opts.sort {
        check_field(&s.field)?;
    }

    let t = safe_table_name(table);
    let mut b = Builder::new(format!(
        r#"SELECT id, created_at, updated_at, deleted_at, data FROM "{t}" WHERE deleted_at IS NULL"#
    ));

    for filter in &opts.filters {
        push_filter(&mut b, filter);
    }

    b.sql.push_str(" ORDER BY ");
    if let Some(sort) = &opts.sort {
        push_sort(&mut b, sort);
    } else {
        b.sql.push_str("created_at DESC");
    }

    let limit = b.bind(PlannedParam::I64(opts.limit));
    b.sql.push_str(" LIMIT ");
    b.sql.push_str(&limit);
    let offset = b.bind(PlannedParam::I64(opts.offset));
    b.sql.push_str(" OFFSET ");
    b.sql.push_str(&offset);

    Ok(Planned {
        sql: b.sql,
        params: b.params,
    })
}

/// Plan the count query: matches `filters` only, ignoring sort/limit/offset.
pub(crate) fn plan_count(table: &str, opts: &DbListQuery) -> DatabaseResult<Planned> {
    for filter in &opts.filters {
        check_field(&filter.field)?;
    }

    let t = safe_table_name(table);
    let mut b = Builder::new(format!(
        r#"SELECT COUNT(*) FROM "{t}" WHERE deleted_at IS NULL"#
    ));

    for filter in &opts.filters {
        push_filter(&mut b, filter);
    }

    Ok(Planned {
        sql: b.sql,
        params: b.params,
    })
}
