//! SQLite filter → SQL path, parallel to [`super::postgres`].

use sqlx::{QueryBuilder, Sqlite};
use uuid::Uuid;

use crate::db::list_query::is_safe_field_name;
use crate::db::list_query::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
};
use crate::db::{DatabaseError as Error, DatabaseResult as Result, Record, safe_table_name};

/// `(json_extract(data, '$.name'))` with a type guard for non-text kinds.
fn field_accessor(name: &str, kind: FieldKind) -> String {
    match kind {
        FieldKind::Text => text_accessor(name),
        FieldKind::Number => format!(
            "(CASE WHEN json_type(data, '$.{name}') IN ('integer', 'real') \
             THEN CAST(json_extract(data, '$.{name}') AS REAL) END)"
        ),
        FieldKind::Boolean => format!(
            "(CASE WHEN json_type(data, '$.{name}') = 'true' \
               OR json_type(data, '$.{name}') = 'false' \
             THEN CASE json_extract(data, '$.{name}') \
               WHEN 1 THEN 1 WHEN 0 THEN 0 ELSE NULL END END)"
        ),
        // ISO-8601 text compares lexicographically; require a four-digit year
        // so bare times don't sneak through.
        FieldKind::Timestamp => format!(
            "(CASE WHEN json_type(data, '$.{name}') = 'text' \
             AND json_extract(data, '$.{name}') GLOB '[0-9][0-9][0-9][0-9]-*' \
             THEN json_extract(data, '$.{name}') END)"
        ),
    }
}

fn text_accessor(name: &str) -> String {
    format!("(json_extract(data, '$.{name}'))")
}

fn push_filter(qb: &mut QueryBuilder<Sqlite>, filter: &DbFilter) -> Result<()> {
    qb.push(" AND ");

    match filter.op {
        DbFilterOp::IsNull => {
            // Absent key and JSON null both yield SQL NULL from json_extract;
            // also accept the literal string 'null' if a value was stored that way.
            qb.push("(json_extract(data, '$.")
                .push(&filter.field)
                .push("') IS NULL OR json_extract(data, '$.")
                .push(&filter.field)
                .push("') = 'null')");
            return Ok(());
        }
        DbFilterOp::IsNotNull => {
            qb.push("(json_type(data, '$.")
                .push(&filter.field)
                .push("') IS NOT NULL AND json_extract(data, '$.")
                .push(&filter.field)
                .push("') IS NOT NULL AND json_extract(data, '$.")
                .push(&filter.field)
                .push("') <> 'null')");
            return Ok(());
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

    let accessor = if filter.op.is_pattern() {
        text_accessor(&filter.field)
    } else {
        field_accessor(&filter.field, filter.kind)
    };
    qb.push(&accessor);

    match filter.op {
        DbFilterOp::Eq => {
            qb.push(" = ");
            push_scalar(qb, filter)?;
        }
        DbFilterOp::Neq => {
            qb.push(" <> ");
            push_scalar(qb, filter)?;
        }
        DbFilterOp::Gt => {
            qb.push(" > ");
            push_scalar(qb, filter)?;
        }
        DbFilterOp::Gte => {
            qb.push(" >= ");
            push_scalar(qb, filter)?;
        }
        DbFilterOp::Lt => {
            qb.push(" < ");
            push_scalar(qb, filter)?;
        }
        DbFilterOp::Lte => {
            qb.push(" <= ");
            push_scalar(qb, filter)?;
        }
        DbFilterOp::Like => {
            qb.push(" LIKE ");
            push_scalar(qb, filter)?;
        }
        DbFilterOp::ILike
        | DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith => {
            qb.push(" LIKE ");
            push_scalar(qb, filter)?;
            qb.push(" COLLATE NOCASE");
        }
        DbFilterOp::In => {
            push_in(qb, filter, false)?;
        }
        DbFilterOp::Nin => {
            push_in(qb, filter, true)?;
        }
        DbFilterOp::IsNull | DbFilterOp::IsNotNull => {}
    }

    Ok(())
}

fn push_scalar(qb: &mut QueryBuilder<Sqlite>, filter: &DbFilter) -> Result<()> {
    match &filter.value {
        DbFilterValue::Text(s) => {
            qb.push_bind(s.clone());
        }
        DbFilterValue::Number(n) => {
            qb.push_bind(*n);
        }
        DbFilterValue::Bool(b) => {
            qb.push_bind(i64::from(*b));
        }
        DbFilterValue::List(_) | DbFilterValue::None => {
            return Err(Error::InvalidJsonKey(filter.field.clone()));
        }
    }
    Ok(())
}

fn push_in(qb: &mut QueryBuilder<Sqlite>, filter: &DbFilter, negated: bool) -> Result<()> {
    let DbFilterValue::List(items) = &filter.value else {
        return Err(Error::InvalidJsonKey(filter.field.clone()));
    };

    if items.is_empty() {
        // Empty IN is never true; empty NOT IN is always true.
        if negated {
            qb.push(" NOT IN (SELECT 1 WHERE 0)");
        } else {
            qb.push(" IN (SELECT 1 WHERE 0)");
        }
        return Ok(());
    }

    if negated {
        qb.push(" NOT IN (");
    } else {
        qb.push(" IN (");
    }

    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        match filter.kind {
            FieldKind::Number => {
                if let Ok(n) = item.parse::<f64>() {
                    qb.push_bind(n);
                } else {
                    qb.push_bind(item.clone());
                }
            }
            FieldKind::Boolean => {
                let b = matches!(item.as_str(), "true" | "1");
                qb.push_bind(i64::from(b));
            }
            FieldKind::Text | FieldKind::Timestamp => {
                qb.push_bind(item.clone());
            }
        }
    }
    qb.push(")");
    Ok(())
}

fn push_sort(qb: &mut QueryBuilder<Sqlite>, sort: &DbSort) {
    qb.push(field_accessor(&sort.field, sort.kind));
    match sort.direction {
        DbDirection::Asc => qb.push(" ASC"),
        DbDirection::Desc => qb.push(" DESC"),
    };
}

fn push_filters(qb: &mut QueryBuilder<Sqlite>, filters: &[DbFilter]) -> Result<()> {
    for filter in filters {
        push_filter(qb, filter)?;
    }
    Ok(())
}

fn check_field_names(filters: &[DbFilter]) -> Result<()> {
    for filter in filters {
        if !is_safe_field_name(&filter.field) {
            return Err(Error::InvalidJsonKey(filter.field.clone()));
        }
    }
    Ok(())
}

/// Build and execute the parameterized list query for SQLite.
pub(crate) async fn run_list(
    pool: &sqlx::SqlitePool,
    table: &str,
    opts: &DbListQuery,
    ids: &[Uuid],
) -> Result<Vec<Record>> {
    let t = safe_table_name(table);

    check_field_names(&opts.filters)?;
    if let Some(s) = &opts.sort
        && !is_safe_field_name(&s.field)
    {
        return Err(Error::InvalidJsonKey(s.field.clone()));
    }

    let mut qb = QueryBuilder::<Sqlite>::new(format!(
        r#"SELECT id, created_at, updated_at, deleted_at, data FROM "{t}" WHERE deleted_at IS NULL"#
    ));

    if !ids.is_empty() {
        qb.push(" AND id IN (");
        for (i, id) in ids.iter().enumerate() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push_bind(id);
        }
        qb.push(")");
    }
    push_filters(&mut qb, &opts.filters)?;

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
pub(crate) async fn run_count(
    pool: &sqlx::SqlitePool,
    table: &str,
    opts: &DbListQuery,
) -> Result<i64> {
    let t = safe_table_name(table);

    check_field_names(&opts.filters)?;

    let mut qb = QueryBuilder::<Sqlite>::new(format!(
        r#"SELECT COUNT(*) FROM "{t}" WHERE deleted_at IS NULL"#
    ));

    push_filters(&mut qb, &opts.filters)?;

    let (count,): (i64,) = qb.build_query_as().fetch_one(pool).await?;
    Ok(count)
}

/// Replace a live row's `data`, but only for a row that also satisfies `scope`.
pub(crate) async fn run_update(
    pool: &sqlx::SqlitePool,
    table: &str,
    id: Uuid,
    data: &serde_json::Value,
    scope: &[DbFilter],
) -> Result<Option<Record>> {
    let t = safe_table_name(table);
    check_field_names(scope)?;

    let data_text = serde_json::to_string(data)
        .map_err(|err| Error::Internal(format!("encoding row data: {err}")))?;

    let mut qb = QueryBuilder::<Sqlite>::new(format!(r#"UPDATE "{t}" SET data = "#));
    qb.push_bind(data_text);
    qb.push(", updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id = ")
        .push_bind(id);
    qb.push(" AND deleted_at IS NULL");
    push_filters(&mut qb, scope)?;
    qb.push(" RETURNING id, created_at, updated_at, deleted_at, data");

    let row = qb.build_query_as::<Record>().fetch_optional(pool).await?;
    Ok(row)
}

/// Soft-delete a live row, but only for a row that also satisfies `scope`.
pub(crate) async fn run_delete(
    pool: &sqlx::SqlitePool,
    table: &str,
    id: Uuid,
    scope: &[DbFilter],
) -> Result<bool> {
    let t = safe_table_name(table);
    check_field_names(scope)?;

    let mut qb = QueryBuilder::<Sqlite>::new(format!(
        r#"UPDATE "{t}" SET deleted_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')"#
    ));
    qb.push(" WHERE id = ").push_bind(id);
    qb.push(" AND deleted_at IS NULL");
    push_filters(&mut qb, scope)?;

    let result = qb.build().execute(pool).await?;
    Ok(result.rows_affected() > 0)
}

/// Evaluate `scope` against a `data` blob that hasn't been stored yet.
pub(crate) async fn run_scope_admits(
    pool: &sqlx::SqlitePool,
    candidate: &serde_json::Value,
    scope: &[DbFilter],
) -> Result<bool> {
    if scope.is_empty() {
        return Ok(true);
    }
    check_field_names(scope)?;

    let mut qb = QueryBuilder::<Sqlite>::new("SELECT EXISTS (SELECT 1 FROM (SELECT ");
    qb.push_bind(candidate.to_string());
    qb.push(" AS data) t WHERE TRUE");
    push_filters(&mut qb, scope)?;
    qb.push(")");

    let (admitted,): (i64,) = qb.build_query_as().fetch_one(pool).await?;
    Ok(admitted != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qb() -> QueryBuilder<Sqlite> {
        QueryBuilder::new("SELECT 1 WHERE 1")
    }

    fn rendered(filter: &DbFilter) -> String {
        let mut builder = qb();
        push_filter(&mut builder, filter).expect("filter renders");
        builder.into_sql().as_str().to_owned()
    }

    fn filter(op: DbFilterOp, kind: FieldKind, value: DbFilterValue) -> DbFilter {
        DbFilter {
            field: "status".to_owned(),
            kind,
            op,
            value,
        }
    }

    #[test]
    fn is_null_uses_json_extract() {
        let sql = rendered(&filter(
            DbFilterOp::IsNull,
            FieldKind::Text,
            DbFilterValue::None,
        ));
        assert!(
            sql.contains("json_extract(data, '$.status') IS NULL"),
            "{sql}"
        );
    }

    #[test]
    fn ilike_becomes_like_collate_nocase() {
        let sql = rendered(&filter(
            DbFilterOp::Contains,
            FieldKind::Text,
            DbFilterValue::Text("%foo%".to_owned()),
        ));
        assert!(sql.contains("LIKE"), "{sql}");
        assert!(sql.contains("COLLATE NOCASE"), "{sql}");
        assert!(!sql.contains("ILIKE"), "{sql}");
    }

    #[test]
    fn in_expands_to_bound_list() {
        let sql = rendered(&filter(
            DbFilterOp::In,
            FieldKind::Text,
            DbFilterValue::List(vec!["a".to_owned(), "b".to_owned()]),
        ));
        assert!(sql.contains(" IN ("), "{sql}");
        assert!(!sql.contains("ANY"), "{sql}");
    }

    #[test]
    fn key_presence_uses_json_type() {
        let sql = rendered(&filter(
            DbFilterOp::IsNotNull,
            FieldKind::Text,
            DbFilterValue::None,
        ));
        assert!(
            sql.contains("json_type(data, '$.status') IS NOT NULL"),
            "{sql}"
        );
    }

    #[test]
    fn number_comparison_guards_with_json_type() {
        let sql = rendered(&filter(
            DbFilterOp::Gte,
            FieldKind::Number,
            DbFilterValue::Number(10.0),
        ));
        assert!(sql.contains("json_type(data, '$.status')"), "{sql}");
        assert!(sql.contains("CAST(json_extract"), "{sql}");
    }
}
