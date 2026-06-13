//! Parameterized SQL builders for `Postgres::list`/`Postgres::count`.
//!
//! Handlers parse the user-facing `?field__op=value&_sort=...&_limit=...`
//! grammar against the field registry and build a [`DbListQuery`] (the value
//! types live in [`crate::list_query`] and are re-exported at the crate root)
//! out of already-validated names, operators, and typed values. This module
//! only ever sees identifiers it whitelist-checks and binds every value as a
//! sqlx parameter — there's no path from raw user input into a SQL fragment.

use sqlx::{Postgres, QueryBuilder};

use crate::list_query::is_safe_field_name;
use crate::list_query::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
};

use crate::{DatabaseError as Error, DatabaseResult as Result, Record, safe_table_name};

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
