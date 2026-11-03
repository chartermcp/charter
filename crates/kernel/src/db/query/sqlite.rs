//! SQLite filter → SQL path, parallel to [`super::postgres`].

use sqlx::{QueryBuilder, Row, Sqlite};
use uuid::Uuid;

use crate::db::list_query::is_safe_field_name;
use crate::db::list_query::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbInclude, DbListQuery, DbRead, DbSort,
    FieldKind,
};
use crate::db::{
    DatabaseError as Error, DatabaseResult as Result, ReadPage, ReadRow, Record, safe_table_name,
};

/// `(json_extract(data, '$.name'))` with a type guard for non-text kinds.
///
/// `data` is the SQL expression for the JSON column (`data`, `p.data`,
/// `i0.data`).
fn field_accessor(data: &str, name: &str, kind: FieldKind) -> String {
    match kind {
        FieldKind::Text => text_accessor(data, name),
        FieldKind::Number => format!(
            "(CASE WHEN json_type({data}, '$.{name}') IN ('integer', 'real') \
             THEN CAST(json_extract({data}, '$.{name}') AS REAL) END)"
        ),
        FieldKind::Boolean => format!(
            "(CASE WHEN json_type({data}, '$.{name}') = 'true' \
               OR json_type({data}, '$.{name}') = 'false' \
             THEN CASE json_extract({data}, '$.{name}') \
               WHEN 1 THEN 1 WHEN 0 THEN 0 ELSE NULL END END)"
        ),
        // ISO-8601 text compares lexicographically; require a four-digit year
        // so bare times don't sneak through.
        FieldKind::Timestamp => format!(
            "(CASE WHEN json_type({data}, '$.{name}') = 'text' \
             AND json_extract({data}, '$.{name}') GLOB '[0-9][0-9][0-9][0-9]-*' \
             THEN json_extract({data}, '$.{name}') END)"
        ),
    }
}

fn text_accessor(data: &str, name: &str) -> String {
    format!("(json_extract({data}, '$.{name}'))")
}

fn push_filter(qb: &mut QueryBuilder<Sqlite>, filter: &DbFilter, data: &str) -> Result<()> {
    qb.push(" AND ");

    match filter.op {
        DbFilterOp::IsNull => {
            // Absent key and JSON null both yield SQL NULL from json_extract;
            // also accept the literal string 'null' if a value was stored that way.
            qb.push("(json_extract(")
                .push(data)
                .push(", '$.")
                .push(&filter.field)
                .push("') IS NULL OR json_extract(")
                .push(data)
                .push(", '$.")
                .push(&filter.field)
                .push("') = 'null')");
            return Ok(());
        }
        DbFilterOp::IsNotNull => {
            qb.push("(json_type(")
                .push(data)
                .push(", '$.")
                .push(&filter.field)
                .push("') IS NOT NULL AND json_extract(")
                .push(data)
                .push(", '$.")
                .push(&filter.field)
                .push("') IS NOT NULL AND json_extract(")
                .push(data)
                .push(", '$.")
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
        text_accessor(data, &filter.field)
    } else {
        field_accessor(data, &filter.field, filter.kind)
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
            // Match Postgres / `escape_like_pattern`: `\` escapes `%`, `_`, `\`.
            // SQLite has no default LIKE escape; without this, `contains` needles
            // that include those characters disagree with Server-Sent Events matching.
            qb.push(" LIKE ");
            push_scalar(qb, filter)?;
            qb.push(" ESCAPE '\\'");
        }
        DbFilterOp::ILike
        | DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith => {
            qb.push(" LIKE ");
            push_scalar(qb, filter)?;
            qb.push(" ESCAPE '\\' COLLATE NOCASE");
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

fn push_sort(qb: &mut QueryBuilder<Sqlite>, sort: &DbSort, data: &str) {
    qb.push(field_accessor(data, &sort.field, sort.kind));
    match sort.direction {
        DbDirection::Asc => qb.push(" ASC"),
        DbDirection::Desc => qb.push(" DESC"),
    };
}

/// List sort, once for the limited page and again after the joins.
///
/// A window rank over `filtered` would sort every match before `LIMIT`.
fn push_page_order(
    qb: &mut QueryBuilder<Sqlite>,
    sort: Option<&DbSort>,
    data: &str,
    created_at: &str,
) {
    if let Some(sort) = sort {
        push_sort(qb, sort, data);
    } else {
        qb.push(created_at).push(" DESC");
    }
}

fn push_filters(qb: &mut QueryBuilder<Sqlite>, filters: &[DbFilter], data: &str) -> Result<()> {
    for filter in filters {
        push_filter(qb, filter, data)?;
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
    push_filters(&mut qb, &opts.filters, "data")?;

    qb.push(" ORDER BY ");
    if let Some(sort) = &opts.sort {
        push_sort(&mut qb, sort, "data");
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

    push_filters(&mut qb, &opts.filters, "data")?;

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
    push_filters(&mut qb, scope, "data")?;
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
    push_filters(&mut qb, scope, "data")?;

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
    push_filters(&mut qb, scope, "data")?;
    qb.push(")");

    let (admitted,): (i64,) = qb.build_query_as().fetch_one(pool).await?;
    Ok(admitted != 0)
}

/// `?` eight, four, four, four, twelve. SQLite `GLOB` has no counted classes.
const UUID_GLOB: &str = "????????-????-????-????-????????????";

fn push_key_list(qb: &mut QueryBuilder<Sqlite>, fields: &[String]) {
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push("'").push(field.as_str()).push("'");
    }
}

/// JSON object of only `fields`. An empty list projects `{}`.
/// `json()` restores booleans, null, arrays, and objects, because
/// `json_each.value` turns JSON booleans into 0/1.
fn push_projection(qb: &mut QueryBuilder<Sqlite>, data: &str, fields: &[String]) {
    if fields.is_empty() {
        qb.push("'{}'");
        return;
    }
    qb.push(
        "COALESCE((SELECT json_group_object(e.key, CASE e.type WHEN 'null' THEN json('null') WHEN 'true' THEN json('true') WHEN 'false' THEN json('false') WHEN 'array' THEN json(e.value) WHEN 'object' THEN json(e.value) ELSE e.value END) FROM json_each(",
    );
    qb.push(data);
    qb.push(") AS e WHERE e.key IN (");
    push_key_list(qb, fields);
    qb.push(")), '{}')");
}

fn parent_alias(parent: &str, with_total: bool) -> &str {
    if with_total && parent == DbInclude::ROOT_PARENT {
        "page"
    } else {
        parent
    }
}

fn push_fk(qb: &mut QueryBuilder<Sqlite>, child: &str, parent_data: &str, fk_field: &str) {
    // sqlx stores `Uuid` as a 16-byte blob. Rows created by the table default
    // are hyphenated text. Accept either, and only when the JSON value has a
    // UUID shape so a bad foreign key cannot abort the statement.
    qb.push("((lower(hex(")
        .push(child)
        .push(".id)) = (CASE WHEN json_extract(")
        .push(parent_data)
        .push(", '$.")
        .push(fk_field)
        .push("') GLOB '")
        .push(UUID_GLOB)
        .push("' THEN replace(lower(json_extract(")
        .push(parent_data)
        .push(", '$.")
        .push(fk_field)
        .push("')), '-', '') END)) OR (")
        .push(child)
        .push(".id = (CASE WHEN json_extract(")
        .push(parent_data)
        .push(", '$.")
        .push(fk_field)
        .push("') GLOB '")
        .push(UUID_GLOB)
        .push("' THEN lower(json_extract(")
        .push(parent_data)
        .push(", '$.")
        .push(fk_field)
        .push("')) END)))");
}

fn push_join(qb: &mut QueryBuilder<Sqlite>, include: &DbInclude, with_total: bool) -> Result<()> {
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

fn push_include_columns(qb: &mut QueryBuilder<Sqlite>, include: &DbInclude) {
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
pub(crate) fn build_read(table: &str, read: &DbRead) -> Result<QueryBuilder<Sqlite>> {
    super::check_read(read)?;
    let table = safe_table_name(table);
    if read.with_total {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "WITH filtered AS (SELECT p.id, p.created_at, p.updated_at, p.deleted_at, p.data FROM \"",
        );
        qb.push(&table);
        qb.push("\" AS p WHERE p.deleted_at IS NULL");
        push_filters(&mut qb, &read.filters, "p.data")?;
        qb.push(
            "), totals AS (SELECT COUNT(*) AS total FROM filtered), page AS (SELECT id, created_at, updated_at, deleted_at, data FROM filtered ORDER BY ",
        );
        push_page_order(&mut qb, read.sort.as_ref(), "data", "created_at");
        qb.push(" LIMIT ").push_bind(read.limit);
        qb.push(" OFFSET ").push_bind(read.offset);
        qb.push(
            ") SELECT totals.total, page.id, page.created_at, page.updated_at, page.deleted_at, ",
        );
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
    let mut qb =
        QueryBuilder::<Sqlite>::new("SELECT p.id, p.created_at, p.updated_at, p.deleted_at, ");
    push_projection(&mut qb, "p.data", &read.fields);
    for include in &read.includes {
        push_include_columns(&mut qb, include);
    }
    qb.push(" FROM \"").push(&table).push("\" AS p");
    for include in &read.includes {
        push_join(&mut qb, include, false)?;
    }
    qb.push(" WHERE p.deleted_at IS NULL AND p.id = ")
        .push_bind(id);
    push_filters(&mut qb, &read.filters, "p.data")?;
    if let Some(sort) = &read.sort {
        qb.push(" ORDER BY ");
        push_sort(&mut qb, sort, "p.data");
    }
    qb.push(" LIMIT ").push_bind(1_i64);
    Ok(qb)
}

fn record_at(row: &sqlx::sqlite::SqliteRow, offset: usize) -> Result<Option<Record>> {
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

fn included_at(
    row: &sqlx::sqlite::SqliteRow,
    offset: usize,
    count: usize,
) -> Result<Vec<Option<Record>>> {
    let mut included = Vec::with_capacity(count);
    for index in 0..count {
        included.push(record_at(row, offset + index * 5)?);
    }
    Ok(included)
}

/// Execute [`build_read`] and split the parent row from each include join.
pub(crate) async fn run_read(
    pool: &sqlx::SqlitePool,
    table: &str,
    read: &DbRead,
) -> Result<ReadPage> {
    let rows = build_read(table, read)?.build().fetch_all(pool).await?;
    if read.with_total {
        let Some(first) = rows.first() else {
            return Err(Error::Internal(
                "resource read returned no total".to_owned(),
            ));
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

    fn qb() -> QueryBuilder<Sqlite> {
        QueryBuilder::new("SELECT 1 WHERE 1")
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
        assert!(sql.contains("ESCAPE '\\'"), "{sql}");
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
            sql.contains("FROM filtered ORDER BY (json_extract(data, '$.title')) ASC"),
            "{sql}"
        );
        assert!(
            sql.ends_with("ORDER BY (json_extract(page.data, '$.title')) ASC"),
            "{sql}"
        );
        assert!(sql.contains("WHEN 'true' THEN json('true')"), "{sql}");
        assert!(sql.contains("LIMIT"), "{sql}");
        assert!(sql.contains("OFFSET"), "{sql}");
        assert!(sql.contains("json_each(page.data)"), "{sql}");
        assert!(sql.contains("'title'"), "{sql}");
        assert!(sql.contains("LEFT JOIN \"users\" AS i0"), "{sql}");
        assert!(sql.contains("LEFT JOIN \"teams\" AS i1"), "{sql}");
        assert!(
            sql.contains("json_extract(page.data, '$.author_id')"),
            "{sql}"
        );
        assert!(sql.contains("json_extract(i0.data, '$.team_id')"), "{sql}");
    }

    #[test]
    fn a_list_without_a_sort_orders_the_page_by_created_at() {
        let mut read = sample_read(true);
        read.sort = None;
        let sql = read_sql(&read);
        assert!(!sql.contains("ROW_NUMBER"), "{sql}");
        assert!(
            sql.contains("FROM filtered ORDER BY created_at DESC"),
            "{sql}"
        );
        assert!(sql.ends_with("ORDER BY page.created_at DESC"), "{sql}");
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
        assert!(sql.contains("json_each(p.data)"), "{sql}");
        assert!(sql.contains("LEFT JOIN \"users\" AS i0"), "{sql}");
    }

    #[test]
    fn an_include_scope_filter_is_qualified_with_the_join_alias() {
        let sql = read_sql(&sample_read(true));
        assert!(sql.contains("json_extract(i0.data, '$.owner_id')"), "{sql}");
        assert!(!sql.contains("json_extract(data, '$.owner_id')"), "{sql}");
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

    async fn insert_row(pool: &sqlx::SqlitePool, table: &str, id: Uuid, data: serde_json::Value) {
        let now = chrono::TimeZone::with_ymd_and_hms(&chrono::Utc, 2024, 1, 1, 0, 0, 0).unwrap();
        let text = serde_json::to_string(&data).unwrap();
        let sql = format!(
            r#"INSERT INTO "{table}" (id, created_at, updated_at, data) VALUES (?, ?, ?, ?)"#
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(now)
            .bind(now)
            .bind(text)
            .execute(pool)
            .await
            .unwrap();
    }

    fn joined_read() -> DbRead {
        DbRead {
            filters: Vec::new(),
            sort: Some(DbSort {
                field: "title".to_owned(),
                kind: FieldKind::Text,
                direction: DbDirection::Asc,
            }),
            limit: 2,
            offset: 0,
            fields: vec!["title".to_owned(), "author_id".to_owned()],
            includes: vec![
                DbInclude {
                    alias: "i0".to_owned(),
                    table: "users".to_owned(),
                    parent: DbInclude::ROOT_PARENT.to_owned(),
                    fk_field: "author_id".to_owned(),
                    filters: vec![DbFilter {
                        field: "name".to_owned(),
                        kind: FieldKind::Text,
                        op: DbFilterOp::Eq,
                        value: DbFilterValue::Text("Ada".to_owned()),
                    }],
                    blocked: false,
                    fields: vec!["name".to_owned(), "team_id".to_owned()],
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
            with_total: true,
        }
    }

    #[tokio::test]
    async fn one_read_projects_fields_joins_includes_and_keeps_total_past_the_page() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        for name in ["posts", "users", "teams"] {
            let sql = crate::db::manager::create_table_sql_sqlite(name);
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&pool)
                .await
                .unwrap();
        }

        let ada = Uuid::new_v4();
        let bob = Uuid::new_v4();
        let team = Uuid::new_v4();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let third = Uuid::new_v4();
        insert_row(
            &pool,
            "teams",
            team,
            serde_json::json!({"name": "Core", "secret": "no"}),
        )
        .await;
        insert_row(
            &pool,
            "users",
            ada,
            serde_json::json!({"name": "Ada", "team_id": team.to_string(), "hidden": "x"}),
        )
        .await;
        insert_row(
            &pool,
            "users",
            bob,
            serde_json::json!({"name": "Bob", "team_id": team.to_string(), "hidden": "y"}),
        )
        .await;
        insert_row(
            &pool,
            "posts",
            third,
            serde_json::json!({"title": "c", "secret": "no", "author_id": bob.to_string()}),
        )
        .await;
        insert_row(
            &pool,
            "posts",
            second,
            serde_json::json!({"title": "b", "secret": "no", "author_id": ada.to_string()}),
        )
        .await;
        insert_row(
            &pool,
            "posts",
            first,
            serde_json::json!({"title": "a", "secret": "no", "author_id": ada.to_string()}),
        )
        .await;

        let read = joined_read();
        let page = run_read(&pool, "posts", &read).await.expect("read");
        assert_eq!(page.total, 3);
        assert_eq!(page.rows.len(), 2);
        assert_eq!(page.rows[0].record.id, first);
        assert_eq!(page.rows[0].record.data["title"], "a");
        assert_eq!(page.rows[1].record.data["title"], "b");
        assert!(page.rows[0].record.data.get("secret").is_none());
        let author = page.rows[0].included[0].as_ref().expect("ada joined");
        assert_eq!(author.id, ada);
        assert_eq!(author.data["name"], "Ada");
        assert!(author.data.get("hidden").is_none());
        let joined_team = page.rows[0].included[1].as_ref().expect("team joined");
        assert_eq!(joined_team.id, team);
        assert_eq!(joined_team.data["name"], "Core");
        assert!(joined_team.data.get("secret").is_none());
        assert_eq!(
            page.rows[1].included[0].as_ref().map(|row| row.id),
            Some(ada)
        );

        let mut past = read.clone();
        past.offset = 10;
        let empty = run_read(&pool, "posts", &past).await.expect("empty page");
        assert_eq!(empty.total, 3);
        assert!(empty.rows.is_empty());

        let mut wide = read;
        wide.limit = 10;
        let all = run_read(&pool, "posts", &wide).await.expect("all rows");
        assert_eq!(all.rows.len(), 3);
        assert_eq!(all.rows[2].record.id, third);
        assert!(all.rows[2].included[0].is_none(), "bob is out of scope");
        assert!(all.rows[2].included[1].is_none());
    }

    #[tokio::test]
    async fn projection_keeps_sqlite_json_types() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let sql = crate::db::manager::create_table_sql_sqlite("posts");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&pool)
            .await
            .unwrap();
        let id = Uuid::new_v4();
        insert_row(
            &pool,
            "posts",
            id,
            serde_json::json!({
                "published": true,
                "off": false,
                "note": null,
                "title": "true",
                "looks": "{\"a\":1}",
                "count": 1,
                "tags": [1],
                "secret": "no"
            }),
        )
        .await;

        let read = DbRead {
            filters: Vec::new(),
            sort: None,
            limit: 1,
            offset: 0,
            fields: vec![
                "published".to_owned(),
                "off".to_owned(),
                "note".to_owned(),
                "title".to_owned(),
                "looks".to_owned(),
                "count".to_owned(),
                "tags".to_owned(),
            ],
            includes: Vec::new(),
            id: None,
            with_total: true,
        };
        let page = run_read(&pool, "posts", &read).await.expect("read");
        let data = &page.rows[0].record.data;
        assert_eq!(data["published"], true);
        assert_eq!(data["off"], false);
        assert!(data["note"].is_null());
        assert_eq!(data["title"], "true");
        assert_eq!(data["looks"], "{\"a\":1}");
        assert_eq!(data["count"], 1);
        assert_eq!(data["tags"], serde_json::json!([1]));
        assert!(data.get("secret").is_none());

        let mut show = read;
        show.with_total = false;
        show.id = Some(id);
        let shown = run_read(&pool, "posts", &show).await.expect("show");
        assert_eq!(shown.rows[0].record.data["published"], true);
        assert_eq!(shown.rows[0].record.data["off"], false);
        assert!(shown.rows[0].record.data["note"].is_null());
    }
}
