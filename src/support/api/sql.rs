//! The single SQL statement behind each API action.
//!
//! Resource rows live in a table named after the resource: `id`, `data` (jsonb), `created_at`,
//! `updated_at` and `deleted_at`. Names come from the registry and are slugs, values are always
//! bound, and every placeholder carries a cast so PostgreSQL never has to infer a type.

use std::fmt::Write as _;

use laravel::db::{self, AssertSqlSafe, Query, Value as DbValue};
use laravel::str::Uuid;
use serde_json::{Map, Value};

use super::query::{Arg, ClientFilter, Column, ListQuery, Op, Operand, Sort};
use crate::support::authz::{Claims, Filter, SqlFilter, filters_to_sql};
use crate::support::registry::{FieldDef, FieldKind, ResourceDef};

/// `jsonb_build_object` takes at most 100 arguments, so wide projections are built in chunks.
const FIELDS_PER_OBJECT: usize = 40;

pub struct Sql {
    text: String,
    args: Vec<Arg>,
}

impl Sql {
    fn new() -> Self {
        Self {
            text: String::new(),
            args: Vec::new(),
        }
    }

    fn push(&mut self, sql: &str) -> &mut Self {
        self.text.push_str(sql);
        self
    }

    fn arg(&mut self, arg: Arg) -> &mut Self {
        let cast = match &arg {
            Arg::Null | Arg::Text(_) => "text",
            Arg::Int(_) => "bigint",
            Arg::Float(_) => "float8",
            Arg::Bool(_) => "boolean",
            Arg::Uuid(_) => "uuid",
            Arg::Timestamp(_) => "timestamptz",
            Arg::Json(_) => "jsonb",
        };

        self.args.push(arg);
        // INTENTIONAL: fmt::Write into String cannot fail.
        let _ = write!(self.text, "${}::{cast}", self.args.len());
        self
    }

    /// Append SQL written with `?` placeholders, binding each value as text.
    fn fragment(&mut self, sql: &str, binds: Vec<Value>) -> &mut Self {
        let mut binds = binds.into_iter();

        for (index, part) in sql.split('?').enumerate() {
            if index > 0 {
                match binds.next() {
                    Some(Value::String(text)) => self.arg(Arg::Text(text)),
                    _ => self.arg(Arg::Null),
                };
            }
            self.text.push_str(part);
        }

        self
    }

    /// Append `AND (...)` for the caller's permission filters.
    fn permission(&mut self, filters: &[Filter], claims: &Claims) -> &mut Self {
        match filters_to_sql(filters, claims) {
            SqlFilter::AllowAll => self,
            SqlFilter::MatchNone => self.push(" AND FALSE"),
            SqlFilter::Clause { sql, binds } => {
                self.push(" AND (");
                self.fragment(&sql, binds);
                self.push(")")
            }
        }
    }

    /// The statement with every value bound, ready to run.
    pub fn query(self) -> laravel::Result<Query<'static>> {
        let mut query = db::default_connection()?.query(AssertSqlSafe(self.text));

        for arg in self.args {
            query = match arg {
                Arg::Null => query.bind(DbValue::Text(None)),
                Arg::Text(text) => query.bind(text),
                Arg::Int(number) => query.bind(number),
                Arg::Float(number) => query.bind(number),
                Arg::Bool(flag) => query.bind(flag),
                Arg::Uuid(id) => query.bind(id),
                Arg::Timestamp(at) => query.bind(at),
                Arg::Json(value) => query.bind(value),
            };
        }

        Ok(query)
    }
}

fn table(resource: &ResourceDef) -> String {
    format!("\"{}\"", resource.name.replace('"', ""))
}

fn key(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

/// A jsonb object holding `names` from the row's `data`, built from `data_expr`.
fn attributes(resource: &ResourceDef, data_expr: &str, names: &[String]) -> String {
    let fields = names.iter().filter_map(|name| resource.field(name)).collect::<Vec<_>>();

    if fields.is_empty() {
        return String::from("'{}'::jsonb");
    }

    fields
        .chunks(FIELDS_PER_OBJECT)
        .map(|chunk| {
            let pairs = chunk
                .iter()
                .map(|field| {
                    let name = key(&field.name);
                    let value = if field.to_many {
                        format!("COALESCE({data_expr}->{name}, '[]'::jsonb)")
                    } else {
                        format!("{data_expr}->{name}")
                    };
                    format!("{name}, {value}")
                })
                .collect::<Vec<_>>()
                .join(", ");

            format!("jsonb_build_object({pairs})")
        })
        .collect::<Vec<_>>()
        .join(" || ")
}

/// Every bound field of the row, as the ledger snapshots it.
fn all_attributes(resource: &ResourceDef, data_expr: &str) -> String {
    let names = resource
        .fields
        .iter()
        .map(|field| field.name.clone())
        .collect::<Vec<_>>();

    attributes(resource, data_expr, &names)
}

fn column_sql(column: &Column) -> String {
    match column {
        Column::System(column) => format!("\"{}\"", column.name()),
        Column::Field(field) => field_sql(field),
    }
}

fn field_sql(field: &FieldDef) -> String {
    let text = format!("(data->>{})", key(&field.name));

    match field.kind {
        kind if kind.is_numeric() => format!("{text}::float8"),
        FieldKind::Boolean => format!("{text}::boolean"),
        _ => text,
    }
}

fn order_by(sort: Option<&Sort>) -> String {
    match sort {
        Some(sort) => format!(
            "{} {} NULLS LAST, \"id\"",
            column_sql(&sort.column),
            if sort.descending { "DESC" } else { "ASC" }
        ),
        None => String::from("\"created_at\", \"id\""),
    }
}

fn push_client_filter(sql: &mut Sql, filter: &ClientFilter) {
    sql.push(" AND (");
    push_filter_clause(sql, filter);
    sql.push(")");
}

fn push_any_filter(sql: &mut Sql, filters: &[ClientFilter]) {
    if filters.is_empty() {
        return;
    }

    sql.push(" AND (");
    for (index, filter) in filters.iter().enumerate() {
        if index > 0 {
            sql.push(" OR ");
        }
        sql.push("(");
        push_filter_clause(sql, filter);
        sql.push(")");
    }
    sql.push(")");
}

fn push_filter_clause(sql: &mut Sql, filter: &ClientFilter) {
    let column = column_sql(&filter.column);

    match (&filter.operand, filter.op) {
        (Operand::None, Op::IsNull) => {
            sql.push(&format!("{column} IS NULL"));
        }
        (Operand::None, _) => {
            sql.push(&format!("{column} IS NOT NULL"));
        }
        (Operand::One(arg), op) => {
            sql.push(&format!("{column} {} ", operator(op)));
            sql.arg(arg.clone());
        }
        (Operand::Many(args), op) => {
            let negate = op == Op::Nin;

            if negate {
                sql.push(&format!("{column} IS NULL OR "));
            }

            sql.push(&format!("{column} {} (", if negate { "NOT IN" } else { "IN" }));

            for (index, arg) in args.iter().enumerate() {
                if index > 0 {
                    sql.push(", ");
                }
                sql.arg(arg.clone());
            }

            sql.push(")");
        }
    }
}

fn operator(op: Op) -> &'static str {
    match op {
        Op::Eq => "=",
        Op::Neq => "IS DISTINCT FROM",
        Op::Gt => ">",
        Op::Gte => ">=",
        Op::Lt => "<",
        Op::Lte => "<=",
        Op::Like => "LIKE",
        Op::Ilike | Op::Contains | Op::StartsWith | Op::EndsWith => "ILIKE",
        Op::In | Op::Nin | Op::IsNull | Op::IsNotNull => unreachable!("handled by operand shape"),
    }
}

/// One row of a list: a `total` that is present even when the page is empty, then the page.
pub fn list(resource: &ResourceDef, query: &ListQuery, filters: &[Filter], claims: &Claims) -> Sql {
    let mut sql = matching_rows(resource, query, filters, claims);
    let matching = std::mem::take(&mut sql.text);
    let order = order_by(query.sort.as_ref());

    sql.push(&format!(
        "SELECT c.total, p.id, p.created_at, p.updated_at, {} AS attrs \
         FROM (SELECT count(*) AS total {matching}) c \
         LEFT JOIN (SELECT id, created_at, updated_at, data {matching}",
        attributes(resource, "p.data", &query.fields)
    ));
    push_window(&mut sql, query, &order);
    sql.push(&format!(") p ON true ORDER BY {order}"));

    sql
}

/// Like [`list`], without counting the matches: only the rows of the page.
pub(crate) fn page_matching(resource: &ResourceDef, query: &ListQuery, filters: &[Filter], claims: &Claims) -> Sql {
    let mut sql = matching_rows(resource, query, filters, claims);
    let matching = std::mem::take(&mut sql.text);

    sql.push(&format!(
        "SELECT id, created_at, updated_at, {} AS attrs {matching}",
        attributes(resource, "data", &query.fields)
    ));
    push_window(&mut sql, query, &order_by(query.sort.as_ref()));

    sql
}

/// `FROM ... WHERE ...` for the live rows a list admits.
fn matching_rows(resource: &ResourceDef, query: &ListQuery, filters: &[Filter], claims: &Claims) -> Sql {
    let mut sql = Sql::new();

    sql.push(&format!("FROM {} WHERE deleted_at IS NULL", table(resource)));
    sql.permission(filters, claims);

    for filter in &query.filters {
        push_client_filter(&mut sql, filter);
    }
    push_any_filter(&mut sql, &query.search_any);

    sql
}

fn push_window(sql: &mut Sql, query: &ListQuery, order: &str) {
    sql.push(&format!(" ORDER BY {order} LIMIT "));
    sql.arg(Arg::Int(query.limit));
    sql.push(" OFFSET ");
    sql.arg(Arg::Int(query.offset));
}

/// One row: how many live records the filters admit, as `total`.
pub fn count(resource: &ResourceDef, filters: &[Filter], claims: &Claims) -> Sql {
    let mut sql = Sql::new();

    sql.push(&format!(
        "SELECT count(*) AS total FROM {} WHERE deleted_at IS NULL",
        table(resource)
    ));
    sql.permission(filters, claims);

    sql
}

pub fn show(resource: &ResourceDef, id: Uuid, fields: &[String], filters: &[Filter], claims: &Claims) -> Sql {
    let mut sql = Sql::new();

    sql.push(&format!(
        "SELECT id, created_at, updated_at, {} AS attrs FROM {} WHERE id = ",
        attributes(resource, "data", fields),
        table(resource)
    ));
    sql.arg(Arg::Uuid(id));
    sql.push(" AND deleted_at IS NULL");
    sql.permission(filters, claims);

    sql
}

/// Every bound field of one live row as `attrs`, locking the row until the transaction ends.
pub(crate) fn lock(resource: &ResourceDef, id: Uuid, filters: &[Filter], claims: &Claims) -> Sql {
    let mut sql = Sql::new();

    sql.push(&format!(
        "SELECT {} AS attrs FROM {} WHERE id = ",
        all_attributes(resource, "data"),
        table(resource)
    ));
    sql.arg(Arg::Uuid(id));
    sql.push(" AND deleted_at IS NULL");
    sql.permission(filters, claims);
    sql.push(" FOR UPDATE");

    sql
}

/// Like [`show`], for every one of `ids` that is live and admitted, in no particular order.
pub(crate) fn show_many(
    resource: &ResourceDef,
    ids: &[Uuid],
    fields: &[String],
    filters: &[Filter],
    claims: &Claims,
) -> Sql {
    let mut sql = Sql::new();

    sql.push(&format!(
        "SELECT id, created_at, updated_at, {} AS attrs FROM {} WHERE id IN (",
        attributes(resource, "data", fields),
        table(resource)
    ));
    for (index, id) in ids.iter().enumerate() {
        if index > 0 {
            sql.push(", ");
        }
        sql.arg(Arg::Uuid(*id));
    }
    sql.push(") AND deleted_at IS NULL");
    sql.permission(filters, claims);

    sql
}

/// The values written to unique fields, which no other live row may hold.
fn uniqueness<'a>(resource: &'a ResourceDef, written: &'a Map<String, Value>) -> Vec<(&'a str, &'a Value)> {
    resource
        .fields
        .iter()
        .filter(|field| field.unique)
        .filter_map(|field| {
            written
                .get(&field.name)
                .filter(|value| !value.is_null())
                .map(|value| (field.name.as_str(), value))
        })
        .collect()
}

fn push_conflict(sql: &mut Sql, resource: &ResourceDef, unique: &[(&str, &Value)], except: Option<Uuid>) {
    sql.push(&format!(
        "conflict AS (SELECT 1 FROM {} WHERE deleted_at IS NULL",
        table(resource)
    ));

    if let Some(id) = except {
        sql.push(" AND id <> ");
        sql.arg(Arg::Uuid(id));
    }

    sql.push(" AND (");

    for (index, (name, value)) in unique.iter().enumerate() {
        if index > 0 {
            sql.push(" OR ");
        }
        // Containment lets the GIN index narrow the rows; equality keeps arrays and objects exact...
        sql.push("(data @> ");
        sql.arg(Arg::Json(Value::Object(Map::from_iter([(
            (*name).to_string(),
            (*value).clone(),
        )]))));
        sql.push(&format!(" AND data->{} = ", key(name)));
        sql.arg(Arg::Json((*value).clone()));
        sql.push(")");
    }

    sql.push(") LIMIT 1)");
}

/// Always one row: how many rows matched (`found`), how many collided with a unique field
/// (`conflicts`), and the written row when it was written.
fn outcome(found: &str, conflicts: &str, attrs: &str) -> String {
    format!(
        "SELECT {found} AS found, {conflicts} AS conflicts, w.id, w.created_at, w.updated_at, {attrs} \
         FROM (SELECT 1) s LEFT JOIN written w ON true"
    )
}

pub fn insert(resource: &ResourceDef, written: &Map<String, Value>, fields: &[String]) -> Sql {
    let mut sql = Sql::new();
    let unique = uniqueness(resource, written);

    sql.push("WITH ");

    if !unique.is_empty() {
        push_conflict(&mut sql, resource, &unique, None);
        sql.push(", ");
    }

    sql.push(&format!(
        "written AS (INSERT INTO {} (id, data, created_at, updated_at) SELECT ",
        table(resource)
    ));
    sql.arg(Arg::Uuid(laravel::str::uuid7()));
    sql.push(", ");
    sql.arg(Arg::Json(Value::Object(written.clone())));
    sql.push(", now(), now()");

    if !unique.is_empty() {
        sql.push(" WHERE NOT EXISTS (SELECT 1 FROM conflict)");
    }

    sql.push(" RETURNING id, created_at, updated_at, data) ");

    let conflicts = if unique.is_empty() {
        "0::bigint"
    } else {
        "(SELECT count(*) FROM conflict)"
    };
    sql.push(&outcome(
        "1::bigint",
        conflicts,
        &format!("{} AS attrs", attributes(resource, "w.data", fields)),
    ));

    sql
}

pub enum Write<'a> {
    /// Merge the written attributes into the row.
    Patch,
    /// Replace the named attributes, keeping the rest.
    Replace { replaced: &'a [String] },
}

/// The outcome of an update, plus every bound field of the written row as `stored`.
pub fn update(
    resource: &ResourceDef,
    id: Uuid,
    written: &Map<String, Value>,
    write: &Write,
    fields: &[String],
    filters: &[Filter],
    claims: &Claims,
) -> Sql {
    let mut sql = Sql::new();
    let unique = uniqueness(resource, written);

    sql.push(&format!(
        "WITH target AS (SELECT id FROM {} WHERE id = ",
        table(resource)
    ));
    sql.arg(Arg::Uuid(id));
    sql.push(" AND deleted_at IS NULL");
    sql.permission(filters, claims);
    sql.push("), ");

    if !unique.is_empty() {
        push_conflict(&mut sql, resource, &unique, Some(id));
        sql.push(", ");
    }

    let base = match write {
        Write::Patch => String::from("data"),
        Write::Replace { replaced } => {
            let removed = replaced
                .iter()
                .map(|name| format!(" - {}::text", key(name)))
                .collect::<String>();
            format!("(data{removed})")
        }
    };

    sql.push(&format!("written AS (UPDATE {} SET data = {base} || ", table(resource)));
    sql.arg(Arg::Json(Value::Object(written.clone())));
    sql.push(", updated_at = now() WHERE id IN (SELECT id FROM target)");

    if !unique.is_empty() {
        sql.push(" AND NOT EXISTS (SELECT 1 FROM conflict)");
    }

    sql.push(" RETURNING id, created_at, updated_at, data) ");

    let conflicts = if unique.is_empty() {
        "0::bigint"
    } else {
        "(SELECT count(*) FROM conflict)"
    };
    sql.push(&outcome(
        "(SELECT count(*) FROM target)",
        conflicts,
        &format!(
            "{} AS attrs, {} AS stored",
            attributes(resource, "w.data", fields),
            all_attributes(resource, "w.data")
        ),
    ));

    sql
}

/// Soft-delete one row and return every bound field it held as `attrs`.
pub fn delete(resource: &ResourceDef, id: Uuid, filters: &[Filter], claims: &Claims) -> Sql {
    let mut sql = Sql::new();

    sql.push(&format!(
        "UPDATE {} SET deleted_at = now(), updated_at = now() WHERE id = ",
        table(resource)
    ));
    sql.arg(Arg::Uuid(id));
    sql.push(" AND deleted_at IS NULL");
    sql.permission(filters, claims);
    sql.push(&format!(" RETURNING id, {} AS attrs", all_attributes(resource, "data")));

    sql
}
