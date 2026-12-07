//! Parameterized SQL builders for the standard-shape data tables, driven by a
//! [`DbListQuery`] (value types in [`crate::db::list_query`]) plus an optional
//! row-scope predicate set. This module only ever sees identifiers it
//! whitelist-checks and binds every value as a sqlx parameter — no path from
//! raw user input into a SQL fragment.

use sqlx::{Postgres, QueryBuilder, Row};
use uuid::Uuid;

use crate::db::list_query::is_safe_field_name;

use crate::db::list_query::{
    DbColumn, DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbInclude, DbListQuery, DbRead, DbRefTableSubquery,
    DbRelationMembership, DbSort, FieldKind,
};

use crate::db::{DatabaseError as Error, DatabaseResult as Result, ReadPage, ReadRow, Record, safe_table_name};

/// `(data->>'name')` with the appropriate cast appended.
///
/// `data` is the SQL expression for the JSON column (`data`, `p.data`,
/// `i0.data`). Every cast but text is guarded by what the stored value actually
/// is, so a row holding `"10"` where the schema says `number` — or `"tomorrow"`
/// where it says `datetime` — compares as NULL (matching nothing) instead of
/// aborting the whole statement with a cast error. The timestamp guard asks the
/// jsonpath engine whether the value reads as a datetime, which is the check
/// that agrees with what `::timestamptz` accepts; its `silent` argument turns a
/// failure into NULL.
fn field_accessor(data: &str, name: &str, kind: FieldKind) -> String {
    match kind {
        FieldKind::Text => text_accessor(data, name),
        FieldKind::Number => format!(
            "(CASE WHEN jsonb_typeof({data}->'{name}') = 'number' \
             THEN ({data}->>'{name}')::numeric END)"
        ),
        FieldKind::Boolean => format!(
            "(CASE WHEN jsonb_typeof({data}->'{name}') = 'boolean' \
             THEN ({data}->>'{name}')::boolean END)"
        ),
        // The jsonpath `.datetime()` test also accepts a bare time like
        // `12:34:56`, which `::timestamptz` refuses, so the value has to start
        // with a four-digit year as well.
        FieldKind::Timestamp => format!(
            "(CASE WHEN jsonb_path_exists({data}, '$.\"{name}\".datetime()', '{{}}', true) \
             AND ({data}->>'{name}') ~ '^[0-9]{{4}}-' \
             THEN ({data}->>'{name}')::timestamptz END)"
        ),
    }
}

/// The field's text form, with no cast. What a `LIKE`/`ILIKE` compares against:
/// a typed accessor would hand Postgres `numeric ~~* text` and fail the whole
/// statement.
fn text_accessor(data: &str, name: &str) -> String {
    format!("({data}->>'{name}')")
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
fn push_filter(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter, data: &str) -> Result<()> {
    qb.push(" AND ");
    push_filter_expr(qb, filter, data)
}

/// Render one filter predicate without a leading ` AND ` (used by `_or` arms).
fn push_filter_expr(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter, data: &str) -> Result<()> {
    if let Some(group) = &filter.or_group {
        if group.is_empty() {
            // An empty OR matches nothing — keep the query fail-closed.
            qb.push("FALSE");
            return Ok(());
        }
        qb.push("(");
        for (i, arm) in group.iter().enumerate() {
            if i > 0 {
                qb.push(" OR ");
            }
            push_filter_expr(qb, arm, data)?;
        }
        qb.push(")");
        return Ok(());
    }

    if let Some(rel) = &filter.relation {
        return push_relation_filter(qb, filter, data, rel);
    }

    if let Some(ref_table) = &filter.ref_table {
        return push_ref_table_filter(qb, filter, data, ref_table);
    }

    if let Some(column) = filter.column {
        return push_column_filter(qb, filter, data, column);
    }

    match filter.op {
        // An absent key and a stored JSON `null` are the same "no value" here,
        // and `is_not_null` is exactly this negated.
        DbFilterOp::IsNull => {
            qb.push("(NOT (")
                .push(data)
                .push(" ? '")
                .push(&filter.field)
                .push("') OR ")
                .push(data)
                .push("->'")
                .push(&filter.field)
                .push("' = 'null'::jsonb)");
            return Ok(());
        }
        DbFilterOp::IsNotNull => {
            qb.push("(")
                .push(data)
                .push(" ? '")
                .push(&filter.field)
                .push("' AND ")
                .push(data)
                .push("->'")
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
        text_accessor(data, &filter.field)
    } else {
        field_accessor(data, &filter.field, filter.kind)
    };
    qb.push(&accessor);
    push_comparison(qb, filter)?;
    Ok(())
}

/// Compare against a real table column (`id` / `created_at` / `updated_at`).
fn push_column_filter(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter, data: &str, column: DbColumn) -> Result<()> {
    let col_sql = column_sql(data, column);
    match filter.op {
        DbFilterOp::IsNull => {
            qb.push(&col_sql).push(" IS NULL");
            return Ok(());
        }
        DbFilterOp::IsNotNull => {
            qb.push(&col_sql).push(" IS NOT NULL");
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
    qb.push(&col_sql);
    push_comparison(qb, filter)?;
    Ok(())
}

/// `data` may be `data`, `p.data`, or `i0.data` — system columns live next to it.
fn column_sql(data: &str, column: DbColumn) -> String {
    let name = column.sql_name();
    let qualified = match data.rsplit_once('.') {
        Some((prefix, _)) => format!("{prefix}.{name}"),
        None => name.to_owned(),
    };
    // Filters bind UUID ids as text; cast so `id = $1` does not need a uuid bind.
    match column {
        DbColumn::Id => format!("{qualified}::text"),
        DbColumn::CreatedAt | DbColumn::UpdatedAt => qualified,
    }
}

/// Parent row id expression paired with a `data` JSON column reference.
fn parent_id_sql(data: &str) -> String {
    match data.rsplit_once('.') {
        Some((prefix, _)) => format!("{prefix}.id"),
        None => "id".to_owned(),
    }
}

/// Permission `refTable`: `field IN/NIN (SELECT ref.field FROM ref.table WHERE
/// ref.claim_field = <claim>)`. Soft-deleted related rows are excluded.
fn push_ref_table_filter(
    qb: &mut QueryBuilder<Postgres>,
    filter: &DbFilter,
    data: &str,
    ref_table: &DbRefTableSubquery,
) -> Result<()> {
    if !is_safe_field_name(&ref_table.field) || !is_safe_field_name(&ref_table.claim_field) {
        return Err(Error::InvalidJsonKey(filter.field.clone()));
    }
    let table = safe_table_name(&ref_table.table);
    if table != ref_table.table || !is_safe_field_name(&ref_table.table) {
        return Err(Error::InvalidJsonKey(ref_table.table.clone()));
    }
    if table.starts_with(crate::db::RESERVED_TABLE_PREFIX) || table.starts_with(crate::db::RELATION_JUNCTION_PREFIX) {
        return Err(Error::InvalidJsonKey(ref_table.table.clone()));
    }

    // Compare as text: both the parent accessor and the related `data->>` values
    // are text, matching how `in` lists bind UUID/string claims today.
    let accessor = filter
        .column
        .map_or_else(|| text_accessor(data, &filter.field), |column| column_sql(data, column));

    let DbFilterValue::Text(claim) = &filter.value else {
        return Err(Error::InvalidJsonKey(filter.field.clone()));
    };

    match filter.op {
        DbFilterOp::In => {
            qb.push(&accessor).push(" IN (");
            push_ref_table_select(qb, &table, ref_table, claim);
            qb.push(")");
        }
        DbFilterOp::Nin => {
            // Mirror list `Nin` (`<> ALL`): NULL / missing parent values do not match.
            qb.push(&accessor).push(" <> ALL (ARRAY(");
            push_ref_table_select(qb, &table, ref_table, claim);
            qb.push(")::text[])");
        }
        DbFilterOp::Eq
        | DbFilterOp::Neq
        | DbFilterOp::Gt
        | DbFilterOp::Gte
        | DbFilterOp::Lt
        | DbFilterOp::Lte
        | DbFilterOp::IsNull
        | DbFilterOp::IsNotNull
        | DbFilterOp::Like
        | DbFilterOp::ILike
        | DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith => {
            return Err(Error::InvalidJsonKey(filter.field.clone()));
        }
    }
    Ok(())
}

fn push_ref_table_select(qb: &mut QueryBuilder<Postgres>, table: &str, ref_table: &DbRefTableSubquery, claim: &str) {
    qb.push(format!(
        r#"SELECT j.data->>'{}' FROM "{}" j WHERE j.deleted_at IS NULL AND j.data->>'{}' IS NOT NULL AND j.data->>'{}' = "#,
        ref_table.field, table, ref_table.field, ref_table.claim_field,
    ));
    qb.push_bind(claim.to_owned());
}

/// Membership against a junction / child table for virtual to-many relations.
fn push_relation_filter(
    qb: &mut QueryBuilder<Postgres>,
    filter: &DbFilter,
    data: &str,
    rel: &DbRelationMembership,
) -> Result<()> {
    if !is_safe_field_name(&rel.source_key) || rel.target_key.as_deref().is_some_and(|k| !is_safe_field_name(k)) {
        return Err(Error::InvalidJsonKey(filter.field.clone()));
    }
    let table = safe_table_name(&rel.table);
    if !table.starts_with(crate::db::RELATION_JUNCTION_PREFIX) && !is_safe_field_name(&rel.table) {
        return Err(Error::InvalidJsonKey(rel.table.clone()));
    }
    let parent_id = parent_id_sql(data);
    let exists = !matches!(filter.op, DbFilterOp::Neq | DbFilterOp::Nin | DbFilterOp::IsNull);
    if exists {
        qb.push("EXISTS (");
    } else {
        qb.push("NOT EXISTS (");
    }
    qb.push(format!(
        r#"SELECT 1 FROM "{table}" j WHERE j.deleted_at IS NULL AND j.data->>'{source}' = {parent_id}::text"#,
        source = rel.source_key,
        parent_id = parent_id,
    ));

    match filter.op {
        DbFilterOp::IsNull | DbFilterOp::IsNotNull => {
            qb.push(")");
            return Ok(());
        }
        DbFilterOp::Eq | DbFilterOp::Neq => {
            qb.push(" AND ");
            push_relation_target(qb, rel);
            qb.push(" = ");
            push_scalar(qb, filter, "")?;
        }
        DbFilterOp::In | DbFilterOp::Nin => {
            qb.push(" AND ");
            push_relation_target(qb, rel);
            qb.push(" = ANY(");
            push_list(qb, filter)?;
            qb.push(")");
        }
        DbFilterOp::Gt
        | DbFilterOp::Gte
        | DbFilterOp::Lt
        | DbFilterOp::Lte
        | DbFilterOp::Like
        | DbFilterOp::ILike
        | DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith => {
            return Err(Error::InvalidJsonKey(filter.field.clone()));
        }
    }
    qb.push(")");
    Ok(())
}

fn push_relation_target(qb: &mut QueryBuilder<Postgres>, rel: &DbRelationMembership) {
    match &rel.target_key {
        Some(key) => {
            qb.push("j.data->>'").push(key.as_str()).push("'");
        }
        None => {
            qb.push("j.id::text");
        }
    }
}

fn push_comparison(qb: &mut QueryBuilder<Postgres>, filter: &DbFilter) -> Result<()> {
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
            // Explicit ESCAPE matches `escape_like_pattern`
            // (Postgres already defaults to `\`, but keep the dialects aligned).
            qb.push(" LIKE ");
            push_scalar(qb, filter, "")?;
            qb.push(" ESCAPE '\\'");
        }
        DbFilterOp::ILike | DbFilterOp::Contains | DbFilterOp::StartsWith | DbFilterOp::EndsWith => {
            // Parser already escaped wildcards and wrapped the value, so all
            // four share this ILIKE arm. The pattern compares as text, so it
            // takes no cast of its own.
            qb.push(" ILIKE ");
            push_scalar(qb, filter, "")?;
            qb.push(" ESCAPE '\\'");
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
    qb.push_bind(items.clone()).push(array_cast_for(filter.kind));
    Ok(())
}

fn order_id_column(created_at: &str) -> String {
    match created_at.rsplit_once('.') {
        Some((prefix, _)) => format!("{prefix}.id"),
        None => "id".to_owned(),
    }
}

fn push_id_tie_breaker(qb: &mut QueryBuilder<Postgres>, id_col: &str, direction: DbDirection) {
    qb.push(", ").push(id_col);
    match direction {
        DbDirection::Asc => {
            qb.push(" ASC");
        }
        DbDirection::Desc => {
            qb.push(" DESC");
        }
    }
}

fn push_sort(qb: &mut QueryBuilder<Postgres>, sort: &DbSort, data: &str, id_col: Option<&str>) {
    if let Some(column) = sort.column {
        qb.push(column_sql(data, column));
    } else {
        qb.push(field_accessor(data, &sort.field, sort.kind));
    }
    match sort.direction {
        DbDirection::Asc => qb.push(" ASC NULLS LAST"),
        DbDirection::Desc => qb.push(" DESC NULLS LAST"),
    };
    if let Some(id_col) = id_col
        && sort.field != "id"
        && sort.column != Some(DbColumn::Id)
    {
        push_id_tie_breaker(qb, id_col, sort.direction);
    }
}

/// List sort, once for the limited page and again after the joins.
///
/// A window rank over `filtered` would sort every match before `LIMIT`.
fn push_page_order(qb: &mut QueryBuilder<Postgres>, sort: Option<&DbSort>, data: &str, created_at: &str) {
    let id_col = order_id_column(created_at);
    if let Some(sort) = sort {
        push_sort(qb, sort, data, Some(&id_col));
    } else {
        qb.push(created_at).push(" DESC");
        push_id_tie_breaker(qb, &id_col, DbDirection::Desc);
    }
}

/// Append every clause in `filters` as ` AND <predicate>`.
///
/// The single place a [`DbFilter`] becomes SQL: list, count, get-by-id,
/// update, delete, and the pre-write scope check all render through it, so a
/// row a read can see is exactly a row a write can reach.
fn push_filters(qb: &mut QueryBuilder<Postgres>, filters: &[DbFilter], data: &str) -> Result<()> {
    for filter in filters {
        push_filter(qb, filter, data)?;
    }
    Ok(())
}

fn check_field_names(filters: &[DbFilter]) -> Result<()> {
    for filter in filters {
        check_filter_names(filter)?;
    }
    Ok(())
}

fn check_filter_names(filter: &DbFilter) -> Result<()> {
    if let Some(group) = &filter.or_group {
        for arm in group {
            check_filter_names(arm)?;
        }
        return Ok(());
    }
    if !is_safe_field_name(&filter.field) {
        return Err(Error::InvalidJsonKey(filter.field.clone()));
    }
    if let Some(rt) = &filter.ref_table {
        if !is_safe_field_name(&rt.table) || !is_safe_field_name(&rt.field) || !is_safe_field_name(&rt.claim_field) {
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
    push_filters(&mut qb, &opts.filters, "data")?;

    qb.push(" ORDER BY ");
    if let Some(sort) = &opts.sort {
        push_sort(&mut qb, sort, "data", Some("id"));
    } else {
        qb.push("created_at DESC");
        push_id_tie_breaker(&mut qb, "id", DbDirection::Desc);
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

    let mut qb = QueryBuilder::<Postgres>::new(format!(r#"SELECT COUNT(*) FROM "{t}" WHERE deleted_at IS NULL"#));

    push_filters(&mut qb, &opts.filters, "data")?;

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
    push_filters(&mut qb, scope, "data")?;
    qb.push(" RETURNING id, created_at, updated_at, deleted_at, data");

    let row = qb.build_query_as::<Record>().fetch_optional(pool).await?;
    Ok(row)
}

/// Soft-delete a live row, but only for a row that also satisfies `scope`.
pub(crate) async fn run_delete<'e, E>(executor: E, table: &str, id: Uuid, scope: &[DbFilter]) -> Result<bool>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let t = safe_table_name(table);
    check_field_names(scope)?;

    let mut qb = QueryBuilder::<Postgres>::new(format!(r#"UPDATE "{t}" SET deleted_at = now()"#));
    qb.push(" WHERE id = ").push_bind(id);
    qb.push(" AND deleted_at IS NULL");
    push_filters(&mut qb, scope, "data")?;

    let result = qb.build().execute(executor).await?;
    Ok(result.rows_affected() > 0)
}

/// `SELECT … FOR UPDATE` a live row that still matches `scope`. Returns
/// `false` when the row is missing, soft-deleted, or outside `scope` — the
/// same outcomes [`run_delete`] refuses to write.
pub(crate) async fn run_lock_live<'e, E>(executor: E, table: &str, id: Uuid, scope: &[DbFilter]) -> Result<bool>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let t = safe_table_name(table);
    check_field_names(scope)?;

    let mut qb = QueryBuilder::<Postgres>::new(format!(r#"SELECT id FROM "{t}" WHERE id = "#));
    qb.push_bind(id);
    qb.push(" AND deleted_at IS NULL");
    push_filters(&mut qb, scope, "data")?;
    qb.push(" FOR UPDATE");

    let row = qb.build().fetch_optional(executor).await?;
    Ok(row.is_some())
}

/// Project system columns beside `data` so permission filters on `id` /
/// `created_at` / `updated_at` (including `_or` / `refTable`) render the same
/// way they do against a real resource row. Values come from the candidate
/// JSON when present; otherwise the columns are NULL and those atoms fail
/// closed without aborting the statement.
const SCOPE_CANDIDATE_PROJECTION: &str = r"
    c AS data,
    NULLIF(c->>'id', '') AS id,
    CASE
      WHEN c ? 'created_at' AND jsonb_typeof(c->'created_at') = 'string'
        THEN NULLIF(c->>'created_at', '')::timestamptz
      ELSE NULL
    END AS created_at,
    CASE
      WHEN c ? 'updated_at' AND jsonb_typeof(c->'updated_at') = 'string'
        THEN NULLIF(c->>'updated_at', '')::timestamptz
      ELSE NULL
    END AS updated_at
";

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
    qb.push(SCOPE_CANDIDATE_PROJECTION);
    qb.push(" FROM (SELECT ");
    qb.push_bind(candidate.to_string());
    qb.push("::jsonb AS c) s) t WHERE TRUE");
    push_filters(&mut qb, scope, "data")?;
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

    let packed =
        serde_json::to_string(candidates).map_err(|err| Error::Internal(format!("packing scope candidates: {err}")))?;

    let mut qb = QueryBuilder::<Postgres>::new("SELECT MIN(t.ord) FROM (SELECT ");
    qb.push(SCOPE_CANDIDATE_PROJECTION);
    qb.push(", e.ord AS ord FROM jsonb_array_elements(");
    qb.push_bind(packed);
    qb.push("::jsonb) WITH ORDINALITY AS e(c, ord)) t WHERE (TRUE");
    push_filters(&mut qb, scope, "data")?;
    qb.push(") IS NOT TRUE");

    let (first,): (Option<i64>,) = qb.build_query_as().fetch_one(pool).await?;
    // `WITH ORDINALITY` counts from one; callers index from zero.
    Ok(first.map(|ord| usize::try_from(ord.saturating_sub(1)).unwrap_or(usize::MAX)))
}

/// Eight-four-four-four-twelve hex, the only shape we will cast to `uuid`.
const UUID_RE: &str = "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$";

fn push_key_list(qb: &mut QueryBuilder<Postgres>, fields: &[String]) {
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push("'").push(field.as_str()).push("'");
    }
}

/// JSON object of only `fields`, read from the raw `data` expression. An empty
/// list projects `{}` so a role with no readable attributes returns no keys.
fn push_projection(qb: &mut QueryBuilder<Postgres>, data: &str, fields: &[String]) {
    if fields.is_empty() {
        qb.push("'{}'::jsonb");
        return;
    }
    qb.push("COALESCE((SELECT jsonb_object_agg(e.key, e.value) FROM jsonb_each(");
    qb.push(data);
    qb.push(") AS e(key, value) WHERE e.key IN (");
    push_key_list(qb, fields);
    qb.push(")), '{}'::jsonb)");
}

fn parent_alias(parent: &str, with_total: bool) -> &str {
    if with_total && parent == DbInclude::ROOT_PARENT {
        "page"
    } else {
        parent
    }
}

fn push_fk(qb: &mut QueryBuilder<Postgres>, child: &str, parent_data: &str, fk_field: &str) {
    qb.push(child)
        .push(".id = (CASE WHEN (")
        .push(parent_data)
        .push("->>'")
        .push(fk_field)
        .push("') ~ '")
        .push(UUID_RE)
        .push("' THEN (")
        .push(parent_data)
        .push("->>'")
        .push(fk_field)
        .push("')::uuid END)");
}

fn push_join(qb: &mut QueryBuilder<Postgres>, include: &DbInclude, with_total: bool) -> Result<()> {
    let table = safe_table_name(&include.table);
    qb.push(" LEFT JOIN \"")
        .push(&table)
        .push("\" AS ")
        .push(&include.alias);
    if include.blocked {
        qb.push(" ON 1=0");
        return Ok(());
    }
    let parent = parent_alias(&include.parent, with_total);
    let parent_data = format!("{parent}.data");
    qb.push(" ON ")
        .push(parent)
        .push(".id IS NOT NULL AND ")
        .push(&include.alias)
        .push(".deleted_at IS NULL AND ");
    push_fk(qb, &include.alias, &parent_data, &include.fk_field);
    let child_data = format!("{}.data", include.alias);
    push_filters(qb, &include.filters, &child_data)?;
    Ok(())
}

fn push_include_columns(qb: &mut QueryBuilder<Postgres>, include: &DbInclude) {
    let alias = &include.alias;
    qb.push(", ")
        .push(alias)
        .push(".id, ")
        .push(alias)
        .push(".created_at, ")
        .push(alias)
        .push(".updated_at, ")
        .push(alias)
        .push(".deleted_at, ");
    let data = format!("{alias}.data");
    push_projection(qb, &data, &include.fields);
}

/// Build the single statement for a resource list (`with_total`) or show.
pub(crate) fn build_read(table: &str, read: &DbRead) -> Result<QueryBuilder<Postgres>> {
    super::check_read(read)?;
    let table = safe_table_name(table);
    if read.with_total {
        let mut qb = QueryBuilder::<Postgres>::new(
            "WITH filtered AS (SELECT p.id, p.created_at, p.updated_at, p.deleted_at, p.data FROM \"",
        );
        qb.push(&table);
        qb.push("\" AS p WHERE p.deleted_at IS NULL");
        push_filters(&mut qb, &read.filters, "p.data")?;
        qb.push(
            "), totals AS (SELECT COUNT(*)::bigint AS total FROM filtered), page AS (SELECT id, created_at, updated_at, deleted_at, data FROM filtered ORDER BY ",
        );
        push_page_order(&mut qb, read.sort.as_ref(), "data", "created_at");
        qb.push(" LIMIT ").push_bind(read.limit);
        qb.push(" OFFSET ").push_bind(read.offset);
        qb.push(") SELECT totals.total, page.id, page.created_at, page.updated_at, page.deleted_at, ");
        push_projection(&mut qb, "page.data", &read.fields);
        for include in &read.includes {
            push_include_columns(&mut qb, include);
        }
        qb.push(" FROM totals LEFT JOIN page ON 1=1");
        for include in &read.includes {
            push_join(&mut qb, include, true)?;
        }
        qb.push(" ORDER BY ");
        push_page_order(&mut qb, read.sort.as_ref(), "page.data", "page.created_at");
        return Ok(qb);
    }

    let id = read
        .id
        .ok_or_else(|| Error::Internal("show read is missing an id".to_owned()))?;
    let mut qb = QueryBuilder::<Postgres>::new("SELECT p.id, p.created_at, p.updated_at, p.deleted_at, ");
    push_projection(&mut qb, "p.data", &read.fields);
    for include in &read.includes {
        push_include_columns(&mut qb, include);
    }
    qb.push(" FROM \"").push(&table).push("\" AS p");
    for include in &read.includes {
        push_join(&mut qb, include, false)?;
    }
    qb.push(" WHERE p.deleted_at IS NULL AND p.id = ").push_bind(id);
    push_filters(&mut qb, &read.filters, "p.data")?;
    if let Some(sort) = &read.sort {
        qb.push(" ORDER BY ");
        push_sort(&mut qb, sort, "p.data", None);
    }
    qb.push(" LIMIT ").push_bind(1_i64);
    Ok(qb)
}

fn record_at(row: &sqlx::postgres::PgRow, offset: usize) -> Result<Option<Record>> {
    let id: Option<Uuid> = row.try_get(offset)?;
    let Some(id) = id else {
        return Ok(None);
    };
    Ok(Some(Record {
        id,
        created_at: row.try_get(offset + 1)?,
        updated_at: row.try_get(offset + 2)?,
        deleted_at: row.try_get(offset + 3)?,
        data: row.try_get(offset + 4)?,
    }))
}

fn included_at(row: &sqlx::postgres::PgRow, offset: usize, count: usize) -> Result<Vec<Vec<Record>>> {
    let mut included = Vec::with_capacity(count);
    for index in 0..count {
        let slot = record_at(row, offset + index * 5)?.map_or_else(Vec::new, |record| vec![record]);
        included.push(slot);
    }
    Ok(included)
}

/// Execute [`build_read`] and split the parent row from each include join.
pub(crate) async fn run_read(pool: &sqlx::PgPool, table: &str, read: &DbRead) -> Result<ReadPage> {
    let rows = build_read(table, read)?.build().fetch_all(pool).await?;
    if read.with_total {
        let Some(first) = rows.first() else {
            return Err(Error::Internal("resource read returned no total".to_owned()));
        };
        let total: i64 = first.try_get(0)?;
        let mut page = Vec::new();
        for row in &rows {
            if let Some(record) = record_at(row, 1)? {
                let included = included_at(row, 6, read.includes.len())?;
                page.push(ReadRow { record, included });
            }
        }
        return Ok(ReadPage { rows: page, total });
    }

    let mut page = Vec::new();
    for row in &rows {
        if let Some(record) = record_at(row, 0)? {
            let included = included_at(row, 5, read.includes.len())?;
            page.push(ReadRow { record, included });
        }
    }
    let total = i64::try_from(page.len()).unwrap_or(i64::MAX);
    Ok(ReadPage { rows: page, total })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qb() -> QueryBuilder<Postgres> {
        QueryBuilder::new("SELECT 1 WHERE true")
    }

    fn rendered(filter: &DbFilter) -> String {
        let mut builder = qb();
        push_filter(&mut builder, filter, "data").expect("filter renders");
        builder.into_sql().as_str().to_owned()
    }

    fn filter(op: DbFilterOp, kind: FieldKind, value: DbFilterValue) -> DbFilter {
        DbFilter {
            field: "status".to_owned(),
            kind,
            op,
            value,
            column: None,
            relation: None,
            ref_table: None,
            or_group: None,
        }
    }

    fn scope_admits_sql(candidate: &serde_json::Value, scope: &[DbFilter]) -> String {
        let mut qb = QueryBuilder::<Postgres>::new("SELECT EXISTS (SELECT 1 FROM (SELECT ");
        qb.push(SCOPE_CANDIDATE_PROJECTION);
        qb.push(" FROM (SELECT ");
        qb.push_bind(candidate.to_string());
        qb.push("::jsonb AS c) s) t WHERE TRUE");
        push_filters(&mut qb, scope, "data").expect("scope filters render");
        qb.push(")");
        qb.into_sql().as_str().to_owned()
    }

    fn owner_or_member_scope(owner: &str, member: &str) -> Vec<DbFilter> {
        vec![DbFilter {
            field: "_or".to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::Eq,
            value: DbFilterValue::None,
            column: None,
            relation: None,
            ref_table: None,
            or_group: Some(vec![
                DbFilter {
                    field: "owner_id".to_owned(),
                    kind: FieldKind::Text,
                    op: DbFilterOp::Eq,
                    value: DbFilterValue::Text(owner.to_owned()),
                    column: None,
                    relation: None,
                    ref_table: None,
                    or_group: None,
                },
                DbFilter {
                    field: "id".to_owned(),
                    kind: FieldKind::Text,
                    op: DbFilterOp::In,
                    value: DbFilterValue::Text(member.to_owned()),
                    column: Some(DbColumn::Id),
                    relation: None,
                    ref_table: Some(DbRefTableSubquery {
                        table: "memberships".to_owned(),
                        field: "list_id".to_owned(),
                        claim_field: "user_id".to_owned(),
                    }),
                    or_group: None,
                },
            ]),
        }]
    }

    #[test]
    fn scope_precheck_sql_projects_system_columns_beside_data() {
        let sql = scope_admits_sql(&serde_json::json!({ "owner_id": "u1" }), &[]);
        assert!(sql.contains("AS id"), "{sql}");
        assert!(sql.contains("AS created_at"), "{sql}");
        assert!(sql.contains("AS updated_at"), "{sql}");
        assert!(sql.contains("AS data") || sql.contains("c AS data"), "{sql}");
    }

    #[test]
    fn scope_precheck_sql_renders_owner_or_member_id_ref_table() {
        let scope = owner_or_member_scope("owner-1", "member-1");
        let sql = scope_admits_sql(
            &serde_json::json!({
                "owner_id": "owner-1",
                "id": "11111111-1111-4111-8111-111111111111"
            }),
            &scope,
        );
        // Real-column accessor for the membership arm, not a missing bare table.
        assert!(
            sql.contains("id::text IN (") || sql.contains("t.id::text IN ("),
            "{sql}"
        );
        assert!(sql.contains(r#"FROM "memberships" j"#), "{sql}");
        assert!(sql.contains("owner_id"), "{sql}");
        assert!(sql.contains(" OR "), "{sql}");
    }

    #[test]
    fn ref_table_in_renders_a_subquery() {
        let f = DbFilter {
            field: "channel_id".to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::In,
            value: DbFilterValue::Text("user-1".to_owned()),
            column: None,
            relation: None,
            ref_table: Some(DbRefTableSubquery {
                table: "memberships".to_owned(),
                field: "channel_id".to_owned(),
                claim_field: "user_id".to_owned(),
            }),
            or_group: None,
        };
        let sql = rendered(&f);
        assert!(
            sql.contains(r#"IN (SELECT j.data->>'channel_id' FROM "memberships" j WHERE j.deleted_at IS NULL"#),
            "{sql}"
        );
        assert!(sql.contains("j.data->>'user_id' = "), "{sql}");
    }

    #[test]
    fn or_group_renders_parenthesized_or() {
        let f = DbFilter {
            field: "_or".to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::Eq,
            value: DbFilterValue::None,
            column: None,
            relation: None,
            ref_table: None,
            or_group: Some(vec![
                DbFilter::data(
                    "owner_id",
                    FieldKind::Text,
                    DbFilterOp::Eq,
                    DbFilterValue::Text("u1".into()),
                ),
                DbFilter::data(
                    "status",
                    FieldKind::Text,
                    DbFilterOp::Eq,
                    DbFilterValue::Text("open".into()),
                ),
            ]),
        };
        let sql = rendered(&f);
        assert!(sql.contains(" AND ("), "{sql}");
        assert!(sql.contains(" OR "), "{sql}");
        assert!(sql.contains("owner_id"), "{sql}");
        assert!(sql.contains("status"), "{sql}");
    }

    #[test]
    fn nin_with_scalar_value_errors_instead_of_matching_everything() {
        let f = filter(
            DbFilterOp::Nin,
            FieldKind::Text,
            DbFilterValue::Text("draft".to_owned()),
        );
        assert!(push_filter(&mut qb(), &f, "data").is_err());
    }

    #[test]
    fn in_with_scalar_value_errors_instead_of_matching_nothing() {
        let f = filter(DbFilterOp::In, FieldKind::Text, DbFilterValue::Text("draft".to_owned()));
        assert!(push_filter(&mut qb(), &f, "data").is_err());
    }

    #[test]
    fn eq_with_list_value_errors_instead_of_binding_null() {
        let f = filter(
            DbFilterOp::Eq,
            FieldKind::Text,
            DbFilterValue::List(vec!["draft".to_owned()]),
        );
        assert!(push_filter(&mut qb(), &f, "data").is_err());
    }

    #[test]
    fn eq_with_none_value_errors_instead_of_binding_null() {
        let f = filter(DbFilterOp::Eq, FieldKind::Text, DbFilterValue::None);
        assert!(push_filter(&mut qb(), &f, "data").is_err());
    }

    #[test]
    fn nin_with_list_value_succeeds() {
        let f = filter(
            DbFilterOp::Nin,
            FieldKind::Text,
            DbFilterValue::List(vec!["draft".to_owned(), "archived".to_owned()]),
        );
        assert!(push_filter(&mut qb(), &f, "data").is_ok());
    }

    #[test]
    fn eq_with_scalar_value_succeeds() {
        let f = filter(DbFilterOp::Eq, FieldKind::Text, DbFilterValue::Text("draft".to_owned()));
        assert!(push_filter(&mut qb(), &f, "data").is_ok());
    }

    #[test]
    fn is_null_accepts_an_absent_key_or_a_stored_json_null() {
        let sql = rendered(&filter(DbFilterOp::IsNull, FieldKind::Text, DbFilterValue::None));
        assert!(sql.contains("NOT (data ? 'status')"), "{sql}");
        assert!(sql.contains("data->'status' = 'null'::jsonb"), "{sql}");
    }

    #[test]
    fn is_not_null_requires_a_present_non_null_key() {
        let sql = rendered(&filter(DbFilterOp::IsNotNull, FieldKind::Text, DbFilterValue::None));
        assert!(sql.contains("data ? 'status'"), "{sql}");
        assert!(sql.contains("data->'status' <> 'null'::jsonb"), "{sql}");
    }

    #[test]
    fn a_number_comparison_casts_to_numeric_rather_than_comparing_text() {
        let sql = rendered(&filter(DbFilterOp::Gte, FieldKind::Number, DbFilterValue::Number(10.0)));
        assert!(sql.contains("::numeric"), "{sql}");
        assert!(sql.contains("jsonb_typeof(data->'status') = 'number'"), "{sql}");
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
        assert!(sql.contains("ESCAPE '\\'"), "{sql}");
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
            column: None,
            relation: None,
            ref_table: None,
            or_group: None,
        };
        assert!(check_field_names(std::slice::from_ref(&f)).is_err());
    }

    fn sample_read(with_total: bool) -> DbRead {
        DbRead {
            filters: vec![filter(
                DbFilterOp::Eq,
                FieldKind::Text,
                DbFilterValue::Text("draft".to_owned()),
            )],
            sort: Some(DbSort {
                field: "title".to_owned(),
                kind: FieldKind::Text,
                direction: DbDirection::Asc,
                column: None,
            }),
            limit: 10,
            offset: 5,
            fields: vec!["title".to_owned(), "status".to_owned()],
            includes: vec![
                DbInclude {
                    alias: "i0".to_owned(),
                    table: "users".to_owned(),
                    parent: DbInclude::ROOT_PARENT.to_owned(),
                    fk_field: "author_id".to_owned(),
                    filters: vec![DbFilter {
                        field: "owner_id".to_owned(),
                        kind: FieldKind::Text,
                        op: DbFilterOp::Eq,
                        value: DbFilterValue::Text("abc".to_owned()),
                        column: None,
                        relation: None,
                        ref_table: None,
                        or_group: None,
                    }],
                    blocked: false,
                    fields: vec!["name".to_owned()],
                },
                DbInclude {
                    alias: "i1".to_owned(),
                    table: "teams".to_owned(),
                    parent: "i0".to_owned(),
                    fk_field: "team_id".to_owned(),
                    filters: Vec::new(),
                    blocked: false,
                    fields: vec!["name".to_owned()],
                },
            ],
            id: None,
            with_total,
        }
    }

    fn read_sql(read: &DbRead) -> String {
        build_read("posts", read)
            .expect("read renders")
            .into_sql()
            .as_str()
            .to_owned()
    }

    #[test]
    fn a_list_is_one_statement_with_filters_sort_page_fields_includes_and_total() {
        let sql = read_sql(&sample_read(true));
        assert!(!sql.contains(';'), "{sql}");
        assert!(sql.contains("totals"), "{sql}");
        assert!(sql.contains("p.data"), "{sql}");
        assert!(!sql.contains("ROW_NUMBER"), "{sql}");
        assert!(
            sql.contains("FROM filtered ORDER BY (data->>'title') ASC NULLS LAST, id ASC"),
            "{sql}"
        );
        assert!(
            sql.ends_with("ORDER BY (page.data->>'title') ASC NULLS LAST, page.id ASC"),
            "{sql}"
        );
        assert!(sql.contains("LIMIT"), "{sql}");
        assert!(sql.contains("OFFSET"), "{sql}");
        assert!(sql.contains("jsonb_each(page.data)"), "{sql}");
        assert!(sql.contains("'title'"), "{sql}");
        assert!(sql.contains("LEFT JOIN \"users\" AS i0"), "{sql}");
        assert!(sql.contains("LEFT JOIN \"teams\" AS i1"), "{sql}");
        assert!(sql.contains("page.data->>'author_id'"), "{sql}");
        assert!(sql.contains("i0.data->>'team_id'"), "{sql}");
    }

    #[test]
    fn a_list_without_a_sort_orders_the_page_by_created_at() {
        let mut read = sample_read(true);
        read.sort = None;
        let sql = read_sql(&read);
        assert!(!sql.contains("ROW_NUMBER"), "{sql}");
        assert!(sql.contains("FROM filtered ORDER BY created_at DESC, id DESC"), "{sql}");
        assert!(sql.ends_with("ORDER BY page.created_at DESC, page.id DESC"), "{sql}");
    }

    #[test]
    fn a_show_adds_the_id_predicate_and_has_no_count() {
        let mut read = sample_read(false);
        read.id = Some(Uuid::nil());
        let sql = read_sql(&read);
        assert!(!sql.contains(';'), "{sql}");
        assert!(!sql.contains("totals"), "{sql}");
        assert!(!sql.contains("ROW_NUMBER"), "{sql}");
        assert!(sql.contains("p.id = "), "{sql}");
        assert!(sql.contains("LIMIT"), "{sql}");
        assert!(sql.contains("jsonb_each(p.data)"), "{sql}");
        assert!(sql.contains("LEFT JOIN \"users\" AS i0"), "{sql}");
    }

    #[test]
    fn an_include_scope_filter_is_qualified_with_the_join_alias() {
        let sql = read_sql(&sample_read(true));
        assert!(sql.contains("i0.data"), "{sql}");
        assert!(sql.contains("owner_id"), "{sql}");
        assert!(!sql.contains("(data->>'owner_id')"), "{sql}");
    }

    #[test]
    fn a_blocked_include_join_matches_nothing() {
        let mut read = sample_read(true);
        read.includes[0].blocked = true;
        let sql = read_sql(&read);
        assert!(sql.contains("LEFT JOIN \"users\" AS i0 ON 1=0"), "{sql}");
        assert!(!sql.contains("owner_id"), "{sql}");
    }

    #[test]
    fn a_field_name_that_is_not_an_identifier_is_rejected_before_it_is_inlined() {
        let mut read = sample_read(true);
        read.fields = vec!["status'; DROP TABLE x --".to_owned()];
        assert!(build_read("posts", &read).is_err());
    }

    #[test]
    fn relation_membership_eq_renders_an_exists_subquery() {
        let f = DbFilter {
            field: "tags".to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::Eq,
            value: DbFilterValue::Text("11111111-1111-1111-1111-111111111111".to_owned()),
            column: None,
            relation: Some(DbRelationMembership {
                table: "rel_items__tags".to_owned(),
                source_key: "items_id".to_owned(),
                target_key: Some("tags_id".to_owned()),
            }),
            ref_table: None,
            or_group: None,
        };
        let sql = rendered(&f);
        assert!(sql.contains("EXISTS ("), "{sql}");
        assert!(sql.contains("rel_items__tags"), "{sql}");
        assert!(sql.contains("items_id"), "{sql}");
        assert!(sql.contains("tags_id"), "{sql}");
        assert!(!sql.contains("data->>'tags'"), "{sql}");
    }

    #[test]
    fn system_created_at_sort_uses_the_row_column() {
        let sort = DbSort {
            field: "created_at".to_owned(),
            kind: FieldKind::Timestamp,
            direction: DbDirection::Desc,
            column: Some(DbColumn::CreatedAt),
        };
        let mut builder = QueryBuilder::new("SELECT 1 ORDER BY ");
        push_sort(&mut builder, &sort, "data", Some("id"));
        let sql = builder.into_sql().as_str().to_owned();
        assert!(sql.contains("created_at DESC"), "{sql}");
        assert!(!sql.contains("data->>'created_at'"), "{sql}");
    }
}
