use std::cmp::Ordering;

use laravel::str::Uuid;
use serde_json::{Number, Value};

use super::resolve::Claims;
use super::types::{CompareOp, Expected, Filter};

/// Outcome of converting permission filters into SQL predicates.
#[derive(Clone, Debug, PartialEq)]
pub enum SqlFilter {
    /// No filters (or empty list) — do not restrict the query.
    AllowAll,
    /// Malformed/unusable filter or unresolved claim — match no rows.
    MatchNone,
    /// Parameterized WHERE fragment (without leading WHERE).
    Clause { sql: String, binds: Vec<Value> },
}

/// Outcome of evaluating filters against an in-memory row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMatch {
    Allow,
    Deny,
}

const SYSTEM_COLUMNS: &[&str] = &["id", "created_at", "updated_at"];

/// Build a SQL WHERE clause for dynamic resource tables.
///
/// System columns (`id`, `created_at`, `updated_at`) are compared as columns.
/// Other fields use `(data->>'field')`, except that stored numbers compare as `numeric` with rule
/// values that are numbers: see [`rule_number`] and [`OrderingBound`]. `refTable` becomes a
/// subquery excluding soft-deleted related rows.
#[must_use]
pub fn filters_to_sql(filters: &[Filter], claims: &Claims) -> SqlFilter {
    if filters.is_empty() {
        return SqlFilter::AllowAll;
    }

    match compile_and(filters, claims) {
        Ok(None) => SqlFilter::AllowAll,
        Ok(Some(clause)) => SqlFilter::Clause {
            sql: clause.sql,
            binds: clause.binds,
        },
        Err(()) => SqlFilter::MatchNone,
    }
}

/// Evaluate whether an in-memory row satisfies permission filters.
///
/// `row` should include system columns at the top level and resource attributes
/// either flattened or nested under `data`.
#[must_use]
pub fn row_matches(filters: &[Filter], row: &Value, claims: &Claims) -> FilterMatch {
    if filters.is_empty() {
        return FilterMatch::Allow;
    }

    if filters.iter().all(|filter| match_filter(filter, row, claims)) {
        FilterMatch::Allow
    } else {
        FilterMatch::Deny
    }
}

#[derive(Clone, Debug)]
struct Compiled {
    sql: String,
    binds: Vec<Value>,
}

fn compile_and(filters: &[Filter], claims: &Claims) -> Result<Option<Compiled>, ()> {
    let mut parts = Vec::with_capacity(filters.len());
    let mut binds = Vec::new();

    for filter in filters {
        let Some(compiled) = compile_filter(filter, claims)? else {
            continue;
        };
        parts.push(format!("({})", compiled.sql));
        binds.extend(compiled.binds);
    }

    if parts.is_empty() {
        return Ok(None);
    }

    Ok(Some(Compiled {
        sql: parts.join(" AND "),
        binds,
    }))
}

fn compile_filter(filter: &Filter, claims: &Claims) -> Result<Option<Compiled>, ()> {
    match filter {
        Filter::And(children) => compile_and(children, claims),
        Filter::Or(children) => {
            if children.is_empty() {
                return Err(());
            }

            let mut parts = Vec::with_capacity(children.len());
            let mut binds = Vec::new();

            for child in children {
                let Some(compiled) = compile_filter(child, claims)? else {
                    continue;
                };
                parts.push(format!("({})", compiled.sql));
                binds.extend(compiled.binds);
            }

            if parts.is_empty() {
                return Err(());
            }

            Ok(Some(Compiled {
                sql: parts.join(" OR "),
                binds,
            }))
        }
        Filter::IsNull { field } => Ok(Some(Compiled {
            sql: format!("{} IS NULL", column_expr(field)),
            binds: Vec::new(),
        })),
        Filter::IsNotNull { field } => Ok(Some(Compiled {
            sql: format!("{} IS NOT NULL", column_expr(field)),
            binds: Vec::new(),
        })),
        Filter::In { field, values } => compile_membership(field, values, true).map(Some),
        Filter::Nin { field, values } => compile_nin(field, values).map(Some),
        Filter::InRef {
            field,
            claim,
            ref_table,
        } => compile_in_ref(field, claim, ref_table, claims, true),
        Filter::NinRef {
            field,
            claim,
            ref_table,
        } => compile_in_ref(field, claim, ref_table, claims, false),
        Filter::Compare { field, op, expected } => {
            let value = resolve_expected(expected, claims)?;

            match op {
                CompareOp::Eq => compile_membership(field, &[value], true),
                CompareOp::Neq => compile_membership(field, &[value], false),
                CompareOp::Gt | CompareOp::Gte | CompareOp::Lt | CompareOp::Lte => {
                    Ok(compile_ordering(field, *op, OrderingBound::new(field, &value)))
                }
            }
            .map(Some)
        }
    }
}

/// `CASE` keeps the cast away from rows that hold anything but a number: PostgreSQL may evaluate
/// the sides of an `AND` in either order.
fn compile_ordering(field: &str, op: CompareOp, bound: OrderingBound) -> Compiled {
    let column = column_expr(field);
    let op = op.sql();

    if is_system_column(field) {
        return match bound.text {
            Some(text) => Compiled {
                sql: format!("{column} {op} ?"),
                binds: vec![Value::String(text)],
            },
            None => match_no_rows(),
        };
    }

    let mut arms = String::new();
    let mut binds = Vec::new();

    if let Some(number) = bound.number {
        arms.push_str(&format!(" WHEN 'number' THEN {column}::numeric {op} ?::numeric"));
        binds.push(Value::String(number));
    }

    if let Some(text) = bound.text {
        for kind in ["string", "boolean"] {
            arms.push_str(&format!(" WHEN '{kind}' THEN {column} {op} ?"));
            binds.push(Value::String(text.clone()));
        }
    }

    if arms.is_empty() {
        return match_no_rows();
    }

    Compiled {
        sql: format!(
            "CASE jsonb_typeof(data->'{}'){arms} ELSE FALSE END",
            escape_ident(field)
        ),
        binds,
    }
}

fn match_no_rows() -> Compiled {
    Compiled {
        sql: String::from("FALSE"),
        binds: Vec::new(),
    }
}

/// `nin` matches a missing or null field, the same way a client `nin` query does. A null among
/// `values` still makes `NOT IN` unknown for every stored value.
fn compile_nin(field: &str, values: &[Value]) -> Result<Compiled, ()> {
    let compiled = compile_membership(field, values, false)?;

    Ok(Compiled {
        sql: format!("({} IS NULL OR {})", column_expr(field), compiled.sql),
        binds: compiled.binds,
    })
}

/// Whether the field equals one of `values`. Stored numbers compare with the values that are
/// numbers, and everything else compares as text. A missing or null field, or a null among `values`
/// that nothing else matched, makes the comparison NULL, which matches no rows either way.
fn compile_membership(field: &str, values: &[Value], positive: bool) -> Result<Compiled, ()> {
    if values.is_empty() {
        return Err(());
    }

    let text_binds = values.iter().map(json_to_text_bind);

    if field == "id" && has_only_canonical_uuids(values) {
        return Ok(Compiled {
            sql: one_of("\"id\"", "?::uuid", values.len(), positive),
            binds: text_binds.collect(),
        });
    }

    let column = column_expr(field);
    let as_text = one_of(&column, "?", values.len(), positive);

    if is_system_column(field) || values.iter().all(|value| rule_number(value).is_none()) {
        return Ok(Compiled {
            sql: as_text,
            binds: text_binds.collect(),
        });
    }

    let mut binds = values
        .iter()
        .filter_map(|value| match value {
            Value::Null => Some(Value::Null),
            other => rule_number(other).map(Value::String),
        })
        .collect::<Vec<_>>();
    let as_number = one_of(&format!("{column}::numeric"), "?::numeric", binds.len(), positive);
    binds.extend(text_binds);

    Ok(Compiled {
        sql: format!(
            "CASE jsonb_typeof(data->'{}') WHEN 'number' THEN {as_number} ELSE {as_text} END",
            escape_ident(field)
        ),
        binds,
    })
}

/// Whether every value is null or spelled exactly as `"id"::text` renders a uuid, so comparing as
/// uuid matches the same rows. PostgreSQL would also accept uppercase and unhyphenated spellings.
fn has_only_canonical_uuids(values: &[Value]) -> bool {
    let mut present = values.iter().filter(|value| !value.is_null()).peekable();

    present.peek().is_some()
        && present.all(|value| {
            value
                .as_str()
                .is_some_and(|text| text.parse::<Uuid>().is_ok_and(|id| id.to_string() == text))
        })
}

fn one_of(column: &str, placeholder: &str, count: usize, positive: bool) -> String {
    if count == 1 {
        return format!("{column} {} {placeholder}", if positive { "=" } else { "<>" });
    }

    let placeholders = std::iter::repeat_n(placeholder, count).collect::<Vec<_>>().join(", ");

    format!("{column} {} ({placeholders})", if positive { "IN" } else { "NOT IN" })
}

fn compile_in_ref(
    field: &str,
    claim: &str,
    ref_table: &super::types::RefTable,
    claims: &Claims,
    positive: bool,
) -> Result<Option<Compiled>, ()> {
    let claim_value = claims.resolve(claim).ok_or(())?;
    let op_sql = if positive { "IN" } else { "NOT IN" };

    Ok(Some(Compiled {
        sql: if positive {
            format!(
                "{} {} (SELECT data->>'{}' FROM \"{}\" WHERE data->>'{}' = ? AND deleted_at IS NULL)",
                column_expr(field),
                op_sql,
                escape_ident(&ref_table.field),
                escape_ident(&ref_table.table),
                escape_ident(&ref_table.claim_field),
            )
        } else {
            format!(
                "({} IS NULL OR {} {} (SELECT data->>'{}' FROM \"{}\" WHERE data->>'{}' = ? AND deleted_at IS NULL))",
                column_expr(field),
                column_expr(field),
                op_sql,
                escape_ident(&ref_table.field),
                escape_ident(&ref_table.table),
                escape_ident(&ref_table.claim_field),
            )
        },
        binds: vec![claim_value],
    }))
}

fn match_filter(filter: &Filter, row: &Value, claims: &Claims) -> bool {
    match filter {
        Filter::And(children) => children.iter().all(|child| match_filter(child, row, claims)),
        Filter::Or(children) => children.iter().any(|child| match_filter(child, row, claims)),
        Filter::IsNull { field } => row_field(row, field).is_none_or(Value::is_null),
        Filter::IsNotNull { field } => row_field(row, field).is_some_and(|value| !value.is_null()),
        Filter::In { field, values } => is_member(field, row, values) == Some(true),
        Filter::Nin { field, values } => nin_matches(field, row, values),
        Filter::InRef { .. } | Filter::NinRef { .. } => {
            // Membership needs the database — fail closed in-memory.
            false
        }
        Filter::Compare { field, op, expected } => {
            // INTENTIONAL: a claim the credential does not carry matches no in-memory row.
            let Ok(expected_value) = resolve_expected(expected, claims) else {
                return false;
            };
            let Some(actual) = row_field(row, field) else {
                return false;
            };

            match op {
                CompareOp::Eq => is_equal(field, actual, &expected_value) == Some(true),
                CompareOp::Neq => is_equal(field, actual, &expected_value) == Some(false),
                CompareOp::Gt => compare(field, actual, &expected_value).is_some_and(Ordering::is_gt),
                CompareOp::Gte => compare(field, actual, &expected_value).is_some_and(Ordering::is_ge),
                CompareOp::Lt => compare(field, actual, &expected_value).is_some_and(Ordering::is_lt),
                CompareOp::Lte => compare(field, actual, &expected_value).is_some_and(Ordering::is_le),
            }
        }
    }
}

fn resolve_expected(expected: &Expected, claims: &Claims) -> Result<Value, ()> {
    match expected {
        Expected::Literal(value) => Ok(value.clone()),
        Expected::Claim(claim) => claims.resolve(claim).ok_or(()),
    }
}

fn row_field<'a>(row: &'a Value, field: &str) -> Option<&'a Value> {
    row.get(field)
        .or_else(|| row.get("data").and_then(|data| data.get(field)))
}

fn is_system_column(field: &str) -> bool {
    SYSTEM_COLUMNS.contains(&field)
}

/// System columns compare as text so claim and literal binds, which are text, match their types.
/// Membership of canonical uuids in `id` skips this and compares as uuid.
/// Timestamps render as `2026-01-15T10:30:00Z`, which orders the same as the instants.
fn column_expr(field: &str) -> String {
    if field == "created_at" || field == "updated_at" {
        format!("to_char(\"{field}\" AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
    } else if is_system_column(field) {
        format!("\"{}\"::text", escape_ident(field))
    } else {
        format!("(data->>'{}')", escape_ident(field))
    }
}

fn escape_ident(value: &str) -> String {
    value.replace('"', "").replace('\'', "''")
}

fn json_to_text_bind(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(text.clone()),
        Value::Null => Value::Null,
        other => Value::String(other.to_string()),
    }
}

/// The value as a number for comparing with stored numbers: a JSON number, or a string (which
/// includes every claim) written as one, unlike `NaN`, `inf` or `+5`.
fn rule_number(value: &Value) -> Option<String> {
    match value {
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) => Decimal::parse(text).map(|_| text.clone()),
        _ => None,
    }
}

/// Whether the row's field equals one of `values`, or `None` where SQL's `IN` is NULL.
fn nin_matches(field: &str, row: &Value, values: &[Value]) -> bool {
    match row_field(row, field) {
        None | Some(Value::Null) => true,
        Some(_) => is_member(field, row, values) == Some(false),
    }
}

fn is_member(field: &str, row: &Value, values: &[Value]) -> Option<bool> {
    let actual = row_field(row, field)?;
    let results = values
        .iter()
        .map(|value| is_equal(field, actual, value))
        .collect::<Vec<_>>();

    if results.contains(&Some(true)) {
        Some(true)
    } else if results.is_empty() || results.contains(&None) {
        None
    } else {
        Some(false)
    }
}

/// Whether a stored value equals a rule's value, or `None` where SQL's `=` is NULL.
fn is_equal(field: &str, actual: &Value, expected: &Value) -> Option<bool> {
    if actual.is_null() || expected.is_null() {
        return None;
    }

    if let (Value::Number(number), Some(expected), false) = (actual, rule_number(expected), is_system_column(field)) {
        return Some(Decimal::parse(&number.to_string())? == Decimal::parse(&expected)?);
    }

    let expected = match expected {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };

    Some(stored_text(actual) == expected)
}

/// The text `->>` returns for a stored value. PostgreSQL puts spaces inside arrays and objects,
/// and orders keys by length and then by bytes.
fn stored_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => jsonb_text(other),
    }
}

fn jsonb_text(value: &Value) -> String {
    match value {
        Value::Array(items) => format!("[{}]", items.iter().map(jsonb_text).collect::<Vec<_>>().join(", ")),
        Value::Object(entries) => {
            let mut entries = entries.iter().collect::<Vec<_>>();
            entries.sort_by_key(|(key, _)| (key.len(), key.as_str()));

            let entries = entries
                .into_iter()
                .map(|(key, value)| format!("{}: {}", Value::from(key.as_str()), jsonb_text(value)))
                .collect::<Vec<_>>();

            format!("{{{}}}", entries.join(", "))
        }
        scalar => scalar.to_string(),
    }
}

/// What an ordering rule compares stored values with. SQL and [`row_matches`] both read it, so
/// they admit the same rows.
///
/// The stored value's JSON type picks the side: numbers compare with `number` by exact decimal
/// value, strings and booleans compare with `text`, and anything else, or a side the rule doesn't
/// have, matches no rows. A number in the rule therefore never matches a number stored as a string.
/// A string in the rule compares with stored strings as text, and with stored numbers only when
/// [`rule_number`] reads it as one.
struct OrderingBound {
    number: Option<String>,
    text: Option<String>,
}

impl OrderingBound {
    fn new(field: &str, value: &Value) -> Self {
        if is_system_column(field) {
            return Self {
                number: None,
                text: value_as_text(value),
            };
        }

        Self {
            number: rule_number(value),
            text: if value.is_number() { None } else { value_as_text(value) },
        }
    }
}

fn compare(field: &str, actual: &Value, expected: &Value) -> Option<Ordering> {
    let bound = OrderingBound::new(field, expected);

    match actual {
        Value::Number(number) if !is_system_column(field) => {
            Some(Decimal::parse(&number.to_string())?.cmp(&Decimal::parse(&bound.number?)?))
        }
        _ => Some(value_as_text(actual)?.cmp(&bound.text?)),
    }
}

/// A JSON number ordered by its decimal value, as PostgreSQL's `numeric` is. `f64` would treat
/// integers above 2^53 that differ by one as equal.
///
/// Equal signs compare by where the point falls, then digit by digit from the left.
#[derive(PartialEq, Eq)]
struct Decimal {
    sign: i8,
    /// Where the decimal point falls, counted from the first significant digit.
    point: i64,
    /// Significant digits, without leading or trailing zeros.
    digits: String,
}

impl Decimal {
    /// The largest exponent, and the most digits after the point, that a number may have. Every
    /// `f64` fits. PostgreSQL's cast to `numeric` fails on exponents that JSON allows.
    const MAX_SCALE: i64 = 400;

    fn parse(text: &str) -> Option<Self> {
        // Rejects anything but JSON's number syntax...
        text.parse::<Number>().ok()?;

        let (sign, unsigned) = match text.strip_prefix('-') {
            Some(unsigned) => (-1, unsigned),
            None => (1, text),
        };
        let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let exponent = exponent.parse::<i64>().ok()?;

        let scale = i64::try_from(fraction.len()).ok()?.checked_sub(exponent)?;

        if exponent > Self::MAX_SCALE || scale > Self::MAX_SCALE {
            return None;
        }

        let all_digits = format!("{whole}{fraction}");
        let significant = all_digits.trim_start_matches('0');

        if significant.is_empty() {
            return Some(Self {
                sign: 0,
                point: 0,
                digits: String::new(),
            });
        }

        let leading_zeros = all_digits.len() - significant.len();

        Some(Self {
            sign,
            point: exponent + i64::try_from(whole.len()).ok()? - i64::try_from(leading_zeros).ok()?,
            digits: significant.trim_end_matches('0').to_string(),
        })
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Self) -> Ordering {
        let magnitude = || {
            self.point
                .cmp(&other.point)
                .then_with(|| self.digits.cmp(&other.digits))
        };

        self.sign.cmp(&other.sign).then_with(|| {
            if self.sign < 0 {
                magnitude().reverse()
            } else {
                magnitude()
            }
        })
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn value_as_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}
