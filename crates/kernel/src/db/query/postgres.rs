//! Parameterized SQL builders for the standard-shape data tables, driven by a
//! [`DbListQuery`] (value types in [`crate::db::list_query`]) plus an optional
//! row-scope predicate set. This module only ever sees identifiers it
//! whitelist-checks and binds every value as a sqlx parameter — no path from
//! raw user input into a SQL fragment.

use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

use crate::db::list_query::is_safe_field_name;
use crate::db::list_query::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
};

use crate::db::{DatabaseError as Error, DatabaseResult as Result, Record, safe_table_name};

/// `(data->>'name')` with the appropriate cast appended.
///
/// Every cast but text is guarded by what the stored value actually is, so a row
/// holding `"10"` where the schema says `number` — or `"tomorrow"` where it says
/// `datetime` — compares as NULL (matching nothing) instead of aborting the whole
/// statement with a cast error. The timestamp guard asks the jsonpath engine
/// whether the value reads as a datetime, which is the check that agrees with
/// what `::timestamptz` accepts; its `silent` argument turns a failure into NULL.
fn field_accessor(name: &str, kind: FieldKind) -> String {
    match kind {
        FieldKind::Text => text_accessor(name),
        FieldKind::Number => format!(
            "(CASE WHEN jsonb_typeof(data->'{name}') = 'number' \
             THEN (data->>'{name}')::numeric END)"
        ),
        FieldKind::Boolean => format!(
            "(CASE WHEN jsonb_typeof(data->'{name}') = 'boolean' \
             THEN (data->>'{name}')::boolean END)"
        ),
        // The jsonpath `.datetime()` test also accepts a bare time like
        // `12:34:56`, which `::timestamptz` refuses, so the value has to start
        // with a four-digit year as well.
        FieldKind::Timestamp => format!(
            "(CASE WHEN jsonb_path_exists(data, '$.\"{name}\".datetime()', '{{}}', true) \
             AND (data->>'{name}') ~ '^[0-9]{{4}}-' \
             THEN (data->>'{name}')::timestamptz END)"
        ),
    }
}

/// The field's text form, with no cast. What a `LIKE`/`ILIKE` compares against:
/// a typed accessor would hand Postgres `numeric ~~* text` and fail the whole
/// statement.
fn text_accessor(name: &str) -> String {
    format!("(data->>'{name}')")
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

/// Cast appended to a scalar bind so it matches the accessor it is compared
/// against. Only timestamps need one: the literal binds as text while the
/// accessor is a `timestamptz`, and there is no `timestamptz > text` operator.
const fn scalar_cast_for(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Text | FieldKind::Number | FieldKind::Boolean => "",
        FieldKind::Timestamp => "::timestamptz",
    }
}

/// Append one filter clause to the query under construction. Caller has
/// already validated that `filter.field` is a safe identifier.
///
/// Errors if `filter.value`'s shape doesn't match `filter.op` (e.g. a scalar
/// value on `In`/`Nin`) rather than silently binding something well-formed
/// but wrong: a scalar bound where `Nin` expects a list would compile to
/// `<> ALL(ARRAY[])`, which is unconditionally true and would return every
/// row instead of the filtered set.
fn push_filter(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter) -> Result<()> {
    qb.push(" AND ");

    match filter.op {
        // An absent key and a stored JSON `null` are the same "no value" here,
        // and `is_not_null` is exactly this negated.
        DbFilterOp::IsNull => {
            qb.push("(NOT (data ? '")
                .push(&filter.field)
                .push("') OR data->'")
                .push(&filter.field)
                .push("' = 'null'::jsonb)");
            return Ok(());
        }
        DbFilterOp::IsNotNull => {
            qb.push("(data ? '")
                .push(&filter.field)
                .push("' AND data->'")
                .push(&filter.field)
                .push("' <> 'null'::jsonb)");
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

    // A pattern match reads the value as text whatever the field's declared
    // type says, so it never takes the typed accessor.
    let accessor = if filter.op.is_pattern() {
        text_accessor(&filter.field)
    } else {
        field_accessor(&filter.field, filter.kind)
    };
    qb.push(&accessor);

    let cast = scalar_cast_for(filter.kind);

    match filter.op {
        DbFilterOp::Eq => {
            qb.push(" = ");
            push_scalar(qb, filter, cast)?;
        }
        DbFilterOp::Neq => {
            qb.push(" <> ");
            push_scalar(qb, filter, cast)?;
        }
        DbFilterOp::Gt => {
            qb.push(" > ");
            push_scalar(qb, filter, cast)?;
        }
        DbFilterOp::Gte => {
            qb.push(" >= ");
            push_scalar(qb, filter, cast)?;
        }
        DbFilterOp::Lt => {
            qb.push(" < ");
            push_scalar(qb, filter, cast)?;
        }
        DbFilterOp::Lte => {
            qb.push(" <= ");
            push_scalar(qb, filter, cast)?;
        }
        DbFilterOp::Like => {
            qb.push(" LIKE ");
            push_scalar(qb, filter, "")?;
        }
        DbFilterOp::ILike
        | DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith => {
            // Parser already escaped wildcards and wrapped the value, so all
            // four share this ILIKE arm. The pattern compares as text, so it
            // takes no cast of its own.
            qb.push(" ILIKE ");
            push_scalar(qb, filter, "")?;
        }
        DbFilterOp::In => {
            qb.push(" = ANY(");
            push_list(qb, filter)?;
            qb.push(")");
        }
        DbFilterOp::Nin => {
            qb.push(" <> ALL(");
            push_list(qb, filter)?;
            qb.push(")");
        }
        DbFilterOp::IsNull | DbFilterOp::IsNotNull => {}
    }

    Ok(())
}

fn push_scalar(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter, cast: &str) -> Result<()> {
    match &filter.value {
        DbFilterValue::Text(s) => {
            qb.push_bind(s.clone()).push(cast);
        }
        DbFilterValue::Number(n) => {
            qb.push_bind(*n).push(cast);
        }
        DbFilterValue::Bool(b) => {
            qb.push_bind(*b).push(cast);
        }
        DbFilterValue::List(_) | DbFilterValue::None => {
            return Err(Error::InvalidJsonKey(filter.field.clone()));
        }
    }
    Ok(())
}

fn push_list(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter) -> Result<()> {
    let DbFilterValue::List(items) = &filter.value else {
        return Err(Error::InvalidJsonKey(filter.field.clone()));
    };
    qb.push_bind(items.clone())
        .push(array_cast_for(filter.kind));
    Ok(())
}

fn push_sort(qb: &mut QueryBuilder<Postgres>, sort: &DbSort) {
    qb.push(field_accessor(&sort.field, sort.kind));
    match sort.direction {
        DbDirection::Asc => qb.push(" ASC NULLS LAST"),
        DbDirection::Desc => qb.push(" DESC NULLS LAST"),
    };
}

/// Append every clause in `filters` as ` AND <predicate>`.
///
/// The single place a [`DbFilter`] becomes SQL: list, count, get-by-id,
/// update, delete, and the pre-write scope check all render through it, so a
/// row a read can see is exactly a row a write can reach.
fn push_filters(qb: &mut QueryBuilder<Postgres>, filters: &[DbFilter]) -> Result<()> {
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

/// Build and execute the parameterized list query. A non-empty `ids` narrows
/// the result to those rows, so one builder serves list, get-by-id, and
/// bulk-by-ids.
pub(crate) async fn run_list(
    pool: &sqlx::PgPool,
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

    let mut qb = QueryBuilder::<Postgres>::new(format!(
        r#"SELECT id, created_at, updated_at, deleted_at, data FROM "{t}" WHERE deleted_at IS NULL"#
    ));

    if !ids.is_empty() {
        qb.push(" AND id = ANY(").push_bind(ids.to_vec()).push(")");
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
/// Populates `meta.total` on JSON:API list responses.
pub(crate) async fn run_count(pool: &sqlx::PgPool, table: &str, opts: &DbListQuery) -> Result<i64> {
    let t = safe_table_name(table);

    check_field_names(&opts.filters)?;

    let mut qb = QueryBuilder::<Postgres>::new(format!(
        r#"SELECT COUNT(*) FROM "{t}" WHERE deleted_at IS NULL"#
    ));

    push_filters(&mut qb, &opts.filters)?;

    let (count,): (i64,) = qb.build_query_as().fetch_one(pool).await?;
    Ok(count)
}

/// Replace a live row's `data`, but only for a row that also satisfies `scope`.
pub(crate) async fn run_update(
    pool: &sqlx::PgPool,
    table: &str,
    id: Uuid,
    data: &serde_json::Value,
    scope: &[DbFilter],
) -> Result<Option<Record>> {
    let t = safe_table_name(table);
    check_field_names(scope)?;

    let mut qb = QueryBuilder::<Postgres>::new(format!(r#"UPDATE "{t}" SET data = "#));
    qb.push_bind(data.clone());
    qb.push(", updated_at = now() WHERE id = ").push_bind(id);
    qb.push(" AND deleted_at IS NULL");
    push_filters(&mut qb, scope)?;
    qb.push(" RETURNING id, created_at, updated_at, deleted_at, data");

    let row = qb.build_query_as::<Record>().fetch_optional(pool).await?;
    Ok(row)
}

/// Soft-delete a live row, but only for a row that also satisfies `scope`.
pub(crate) async fn run_delete(
    pool: &sqlx::PgPool,
    table: &str,
    id: Uuid,
    scope: &[DbFilter],
) -> Result<bool> {
    let t = safe_table_name(table);
    check_field_names(scope)?;

    let mut qb = QueryBuilder::<Postgres>::new(format!(r#"UPDATE "{t}" SET deleted_at = now()"#));
    qb.push(" WHERE id = ").push_bind(id);
    qb.push(" AND deleted_at IS NULL");
    push_filters(&mut qb, scope)?;

    let result = qb.build().execute(pool).await?;
    Ok(result.rows_affected() > 0)
}

/// Evaluate `scope` against a `data` blob that hasn't been stored yet, using
/// the same predicates the read path renders.
pub(crate) async fn run_scope_admits(
    pool: &sqlx::PgPool,
    candidate: &serde_json::Value,
    scope: &[DbFilter],
) -> Result<bool> {
    if scope.is_empty() {
        return Ok(true);
    }
    check_field_names(scope)?;

    let mut qb = QueryBuilder::<Postgres>::new("SELECT EXISTS (SELECT 1 FROM (SELECT ");
    qb.push_bind(candidate.to_string());
    qb.push("::jsonb AS data) t WHERE TRUE");
    push_filters(&mut qb, scope)?;
    qb.push(")");

    let (admitted,): (bool,) = qb.build_query_as().fetch_one(pool).await?;
    Ok(admitted)
}

/// Position of the first candidate in `candidates` that `scope` would exclude,
/// or `None` when every one is admitted.
///
/// One statement for the whole batch: an import of fifty thousand rows would
/// otherwise take fifty thousand round trips to pre-check. A clause that
/// evaluates to NULL for a candidate counts as excluded, matching
/// [`run_scope_admits`], where a NULL predicate produces no row.
pub(crate) async fn run_scope_rejects_any(
    pool: &sqlx::PgPool,
    candidates: &[serde_json::Value],
    scope: &[DbFilter],
) -> Result<Option<usize>> {
    if scope.is_empty() || candidates.is_empty() {
        return Ok(None);
    }
    check_field_names(scope)?;

    let packed = serde_json::to_string(candidates)
        .map_err(|err| Error::Internal(format!("packing scope candidates: {err}")))?;

    let mut qb = QueryBuilder::<Postgres>::new("SELECT MIN(e.ord) FROM jsonb_array_elements(");
    qb.push_bind(packed);
    qb.push("::jsonb) WITH ORDINALITY AS e(data, ord) WHERE (TRUE");
    push_filters(&mut qb, scope)?;
    qb.push(") IS NOT TRUE");

    let (first,): (Option<i64>,) = qb.build_query_as().fetch_one(pool).await?;
    // `WITH ORDINALITY` counts from one; callers index from zero.
    Ok(first.map(|ord| usize::try_from(ord.saturating_sub(1)).unwrap_or(usize::MAX)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qb() -> QueryBuilder<Postgres> {
        QueryBuilder::new("SELECT 1 WHERE true")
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
    fn nin_with_scalar_value_errors_instead_of_matching_everything() {
        let f = filter(
            DbFilterOp::Nin,
            FieldKind::Text,
            DbFilterValue::Text("draft".to_owned()),
        );
        assert!(push_filter(&mut qb(), &f).is_err());
    }

    #[test]
    fn in_with_scalar_value_errors_instead_of_matching_nothing() {
        let f = filter(
            DbFilterOp::In,
            FieldKind::Text,
            DbFilterValue::Text("draft".to_owned()),
        );
        assert!(push_filter(&mut qb(), &f).is_err());
    }

    #[test]
    fn eq_with_list_value_errors_instead_of_binding_null() {
        let f = filter(
            DbFilterOp::Eq,
            FieldKind::Text,
            DbFilterValue::List(vec!["draft".to_owned()]),
        );
        assert!(push_filter(&mut qb(), &f).is_err());
    }

    #[test]
    fn eq_with_none_value_errors_instead_of_binding_null() {
        let f = filter(DbFilterOp::Eq, FieldKind::Text, DbFilterValue::None);
        assert!(push_filter(&mut qb(), &f).is_err());
    }

    #[test]
    fn nin_with_list_value_succeeds() {
        let f = filter(
            DbFilterOp::Nin,
            FieldKind::Text,
            DbFilterValue::List(vec!["draft".to_owned(), "archived".to_owned()]),
        );
        assert!(push_filter(&mut qb(), &f).is_ok());
    }

    #[test]
    fn eq_with_scalar_value_succeeds() {
        let f = filter(
            DbFilterOp::Eq,
            FieldKind::Text,
            DbFilterValue::Text("draft".to_owned()),
        );
        assert!(push_filter(&mut qb(), &f).is_ok());
    }

    #[test]
    fn is_null_accepts_an_absent_key_or_a_stored_json_null() {
        let sql = rendered(&filter(
            DbFilterOp::IsNull,
            FieldKind::Text,
            DbFilterValue::None,
        ));
        assert!(sql.contains("NOT (data ? 'status')"), "{sql}");
        assert!(sql.contains("data->'status' = 'null'::jsonb"), "{sql}");
    }

    #[test]
    fn is_not_null_requires_a_present_non_null_key() {
        let sql = rendered(&filter(
            DbFilterOp::IsNotNull,
            FieldKind::Text,
            DbFilterValue::None,
        ));
        assert!(sql.contains("data ? 'status'"), "{sql}");
        assert!(sql.contains("data->'status' <> 'null'::jsonb"), "{sql}");
    }

    #[test]
    fn a_number_comparison_casts_to_numeric_rather_than_comparing_text() {
        let sql = rendered(&filter(
            DbFilterOp::Gte,
            FieldKind::Number,
            DbFilterValue::Number(10.0),
        ));
        assert!(sql.contains("::numeric"), "{sql}");
        assert!(
            sql.contains("jsonb_typeof(data->'status') = 'number'"),
            "{sql}"
        );
    }

    #[test]
    fn a_timestamp_comparison_casts_the_bound_literal_to_timestamptz() {
        let sql = rendered(&filter(
            DbFilterOp::Gt,
            FieldKind::Timestamp,
            DbFilterValue::Text("2024-06-01T00:00:00Z".to_owned()),
        ));
        assert!(sql.contains("> $1::timestamptz"), "{sql}");
    }

    #[test]
    fn a_timestamp_accessor_is_guarded_so_an_unreadable_value_is_null() {
        let sql = rendered(&filter(
            DbFilterOp::Lte,
            FieldKind::Timestamp,
            DbFilterValue::Text("2024-06-01T00:00:00Z".to_owned()),
        ));
        assert!(
            sql.contains(r#"jsonb_path_exists(data, '$."status".datetime()', '{}', true)"#),
            "{sql}"
        );
    }

    /// A pattern match compares the text form, so binding its pattern as a
    /// timestamp would fail on every value.
    #[test]
    fn a_pattern_operator_binds_its_pattern_without_a_cast() {
        let sql = rendered(&filter(
            DbFilterOp::Contains,
            FieldKind::Timestamp,
            DbFilterValue::Text("%06%".to_owned()),
        ));
        assert!(sql.contains("ILIKE $1"), "{sql}");
        assert!(!sql.contains("$1::timestamptz"), "{sql}");
    }

    /// A bare time like `12:34:56` passes the jsonpath datetime test but not the
    /// cast, so the accessor anchors on a four-digit year too.
    #[test]
    fn a_timestamp_accessor_also_requires_a_four_digit_year() {
        let sql = rendered(&filter(
            DbFilterOp::Gt,
            FieldKind::Timestamp,
            DbFilterValue::Text("2024-06-01T00:00:00Z".to_owned()),
        ));
        assert!(sql.contains(r"(data->>'status') ~ '^[0-9]{4}-'"), "{sql}");
    }

    #[test]
    fn a_timestamp_list_is_cast_to_a_timestamptz_array() {
        let sql = rendered(&filter(
            DbFilterOp::In,
            FieldKind::Timestamp,
            DbFilterValue::List(vec!["2024-06-01T00:00:00Z".to_owned()]),
        ));
        assert!(sql.contains("::timestamptz[]"), "{sql}");
    }

    #[test]
    fn a_field_name_that_is_not_an_identifier_is_rejected() {
        let f = DbFilter {
            field: "status'; DROP TABLE x --".to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::Eq,
            value: DbFilterValue::Text("draft".to_owned()),
        };
        assert!(check_field_names(std::slice::from_ref(&f)).is_err());
    }
}
