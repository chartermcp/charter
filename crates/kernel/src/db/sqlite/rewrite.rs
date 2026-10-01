//! Rewrite Postgres-oriented repository SQL into SQLite-compatible form.
//!
//! See `internal/sqlite-execute-sql-rewrite-strategy.md` for the idiom catalog.
//!
//! Indices come from ASCII keyword / `$n` scans over repository SQL, so byte
//! slicing is intentional and safe for that input.

#![allow(clippy::string_slice)]

/// How [`super::run_execute`] should turn each fetched row into JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RewriteMode {
    /// Multi-column row → `Value::Object` via column names.
    RowObject,
    /// Single scalar cell → JSON (string/number/bool/null).
    ScalarJson,
    /// Single TEXT cell that is already a JSON document (`json_array`, etc.).
    PassthroughJson,
    /// `to_jsonb` of a boolean expression (`EXISTS`). SQLite returns 0/1.
    ScalarBool,
}

/// Result of rewriting a Postgres SQL string for SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RewrittenSql {
    pub sql: String,
    pub mode: RewriteMode,
}

/// Apply the Postgres→SQLite rewrite rules in order. Unit-tested against real
/// repository SQL strings.
pub(crate) fn rewrite_pg_sql_for_sqlite(sql: &str) -> RewrittenSql {
    let mut s = sql.to_owned();
    let mut mode = RewriteMode::RowObject;

    // Structural: CTE DML (before mechanical, so inner casts still rewrite).
    if let Some(inner) = extract_cte_dml(&s) {
        s = inner;
    }

    // Imports-shaped rewrites (before stripping casts they depend on).
    s = rewrite_jsonb_array_elements(&s);
    s = rewrite_any_array_jsonb_elements(&s);
    s = rewrite_jsonb_build_array_filter(&s);

    // to_jsonb projection / RETURNING.
    let (next, next_mode) = rewrite_to_jsonb(&s, mode);
    s = next;
    mode = next_mode;

    // Mechanical.
    s = strip_param_casts(&s);
    s = strip_bare_type_casts(&s);
    s = rewrite_now(&s);
    s = rewrite_bool_literals(&s);

    RewrittenSql { sql: s, mode }
}

/// `WITH name AS ( INSERT|UPDATE … RETURNING * ) SELECT to_jsonb(name) FROM name`
/// → the inner DML alone.
fn extract_cte_dml(sql: &str) -> Option<String> {
    let trimmed = sql.trim_start();
    if trimmed.len() < 4 || !trimmed[..4].eq_ignore_ascii_case("with") {
        return None;
    }
    let open = find_cte_as_paren(trimmed)?;
    let body_end = find_matching_paren(trimmed, open)?;
    let body = trimmed[open + 1..body_end].trim();

    let upper = body.to_ascii_uppercase();
    if !(upper.starts_with("INSERT") || upper.starts_with("UPDATE") || upper.starts_with("DELETE"))
    {
        return None;
    }
    let after = trimmed[body_end + 1..].trim_start();
    if !after.to_ascii_lowercase().contains("to_jsonb") {
        return None;
    }
    Some(body.to_owned())
}

fn find_cte_as_paren(sql: &str) -> Option<usize> {
    let lower = sql.to_ascii_lowercase();
    if let Some(rel) = lower.find(" as (") {
        return Some(rel + 4);
    }
    if let Some(rel) = lower.find(" as(") {
        return Some(rel + 3);
    }
    None
}

const fn find_matching_paren(s: &str, open_idx: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    if open_idx >= bytes.len() || bytes[open_idx] != b'(' {
        return None;
    }
    let mut depth = 0i32;
    let mut in_single = false;
    let mut i = open_idx;
    while i < bytes.len() {
        let c = bytes[i];
        if in_single {
            if c == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' => in_single = true,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn rewrite_to_jsonb(sql: &str, mode: RewriteMode) -> (String, RewriteMode) {
    let lower = sql.to_ascii_lowercase();

    if let Some(idx) = lower.find("returning to_jsonb(") {
        let after = &sql[idx + "returning to_jsonb(".len()..];
        let close = after.find(')').unwrap_or(0);
        let inner = after[..close].trim();
        let rest = &after[close + 1..];
        if is_simple_ident(inner) {
            let mode = if is_likely_scalar_column(inner) {
                RewriteMode::ScalarJson
            } else {
                RewriteMode::RowObject
            };
            let replacement = if mode == RewriteMode::ScalarJson {
                format!("RETURNING {inner}{rest}")
            } else {
                format!("RETURNING *{rest}")
            };
            return (format!("{}{replacement}", &sql[..idx]), mode);
        }
    }

    if let Some(projection) = match_select_to_jsonb_expr(sql) {
        let mode = if projection.boolean {
            RewriteMode::ScalarBool
        } else {
            RewriteMode::ScalarJson
        };
        return (projection.sql, mode);
    }

    if let Some((alias, rest_from)) = match_select_to_jsonb_alias(sql) {
        return (
            format!("SELECT {alias}.* {rest_from}"),
            RewriteMode::RowObject,
        );
    }

    if lower.contains("json_array(") && !lower.contains(" to_jsonb(") {
        return (sql.to_owned(), RewriteMode::PassthroughJson);
    }

    (sql.to_owned(), mode)
}

fn is_simple_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_likely_scalar_column(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "id" | "count" | "exists" | "n" | "c" | "total"
    )
}

struct ScalarProjection {
    sql: String,
    boolean: bool,
}

fn match_select_to_jsonb_expr(sql: &str) -> Option<ScalarProjection> {
    let trimmed = sql.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("select to_jsonb(") {
        return None;
    }
    let open = "select to_jsonb(".len();
    let close = find_matching_paren(trimmed, open - 1)?;
    let inner = trimmed[open..close].trim();
    let rest = trimmed[close + 1..].trim_start();
    if inner.contains('(') || inner.contains('*') {
        return Some(ScalarProjection {
            sql: format!("SELECT {inner} {rest}"),
            boolean: is_bool_scalar(inner),
        });
    }
    None
}

/// `EXISTS` and boolean literals. Postgres `to_jsonb` emits JSON bools; SQLite
/// stores the same expressions as integers.
fn is_bool_scalar(expr: &str) -> bool {
    let lower = expr.trim().to_ascii_lowercase();
    lower.starts_with("exists")
        || lower.starts_with("not exists")
        || lower == "true"
        || lower == "false"
}

fn match_select_to_jsonb_alias(sql: &str) -> Option<(String, String)> {
    let trimmed = sql.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("select to_jsonb(") {
        return None;
    }
    let open = "select to_jsonb(".len();
    let close = find_matching_paren(trimmed, open - 1)?;
    let inner = trimmed[open..close].trim();
    if !is_simple_ident(inner) {
        return None;
    }
    let rest = trimmed[close + 1..].trim_start();
    if !rest.to_ascii_lowercase().starts_with("from") {
        return None;
    }
    Some((inner.to_owned(), rest.to_owned()))
}

fn rewrite_jsonb_array_elements(sql: &str) -> String {
    let mut s = sql.to_owned();
    for pat in ["jsonb_array_elements_text(", "jsonb_array_elements("] {
        while let Some(idx) = find_ci(&s, pat) {
            let open = idx + pat.len() - 1;
            let Some(close) = find_matching_paren(&s, open) else {
                break;
            };
            let mut args = s[open + 1..close].trim().to_owned();
            if let Some(stripped) = strip_trailing_cast(&args, "jsonb") {
                args = stripped;
            }
            let is_text = pat.contains("_text");
            let replacement = format!("json_each({args})");
            s = format!("{}{replacement}{}", &s[..idx], &s[close + 1..]);
            if !is_text {
                s = rewrite_json_each_element_access(&s);
            }
        }
    }
    s
}

fn rewrite_json_each_element_access(sql: &str) -> String {
    // e->>'x' / e->'x' → e.value->>'x' / e.value->'x', without double-prefixing.
    let mut out = String::with_capacity(sql.len() + 16);
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let at_element_arrow = i + 2 < bytes.len()
            && (bytes[i] == b'e' || bytes[i] == b'E')
            && bytes[i + 1] == b'-'
            && (bytes[i + 2] == b'>' || bytes[i + 2] == b'-')
            && (i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
            && !out_ends_with_dot_value(&out);
        if at_element_arrow {
            out.push_str("e.value");
            i += 1;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn out_ends_with_dot_value(s: &str) -> bool {
    s.as_bytes().ends_with(b".value")
}

fn rewrite_any_array_jsonb_elements(sql: &str) -> String {
    // = ANY(ARRAY(SELECT jsonb_array_elements_text($n::jsonb)::uuid))
    // → IN (SELECT value FROM json_each($n))
    let lower = sql.to_ascii_lowercase();
    let needle = "= any(array(select jsonb_array_elements_text(";
    let Some(idx) = lower.find(needle) else {
        return sql.to_owned();
    };
    let args_open = idx + needle.len() - 1;
    let Some(args_close) = find_matching_paren(sql, args_open) else {
        return sql.to_owned();
    };
    let after = &sql[args_close + 1..];
    let mut consumed = 0usize;
    let rest = after.trim_start();
    consumed += after.len() - rest.len();
    let mut rest_l = after[consumed..].to_ascii_lowercase();
    if rest_l.starts_with("::uuid") {
        consumed += 6;
        rest_l = after[consumed..].to_ascii_lowercase();
    }
    let trimmed = rest_l.trim_start();
    consumed += rest_l.len() - trimmed.len();
    if !trimmed.starts_with(')') {
        return sql.to_owned();
    }
    consumed += 1;
    let trimmed2 = after[consumed..].to_ascii_lowercase();
    let t2 = trimmed2.trim_start();
    consumed += trimmed2.len() - t2.len();
    if !t2.starts_with(')') {
        return sql.to_owned();
    }
    consumed += 1;

    let mut args = sql[args_open + 1..args_close].trim().to_owned();
    if let Some(stripped) = strip_trailing_cast(&args, "jsonb") {
        args = stripped;
    }
    let replacement = format!(" IN (SELECT value FROM json_each({args}))");
    format!(
        "{}{replacement}{}",
        &sql[..idx],
        &sql[args_close + 1 + consumed..]
    )
}

fn rewrite_jsonb_build_array_filter(sql: &str) -> String {
    if find_ci(sql, "jsonb_build_array(").is_none() {
        return sql.to_owned();
    }
    let mut s = sql.to_owned();
    if let Some(idx) = find_ci(&s, "jsonb_build_array(") {
        s = format!(
            "{}json_array({}",
            &s[..idx],
            &s[idx + "jsonb_build_array(".len()..]
        );
    }
    // COUNT(*) FILTER (WHERE …)::bigint → SUM(CASE WHEN … THEN 1 ELSE 0 END)
    while let Some(idx) = find_ci(&s, "count(*) filter (where ") {
        let filter_open = idx + "count(*) filter ".len();
        let Some(filter_close) = find_matching_paren(&s, filter_open) else {
            break;
        };
        let where_clause = s[filter_open + 1..filter_close].trim();
        let cond = where_clause
            .strip_prefix("WHERE")
            .or_else(|| where_clause.strip_prefix("where"))
            .or_else(|| where_clause.strip_prefix("Where"))
            .unwrap_or(where_clause)
            .trim();
        let mut end = filter_close + 1;
        let after_l = s[end..].to_ascii_lowercase();
        if after_l.starts_with("::bigint") {
            end += 8;
        } else if after_l.starts_with("::int") {
            end += 5;
        }
        let replacement = format!("SUM(CASE WHEN {cond} THEN 1 ELSE 0 END)");
        s = format!("{}{replacement}{}", &s[..idx], &s[end..]);
    }
    s
}

fn strip_param_casts(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let param = &sql[start..i];
            if i + 1 < bytes.len() && bytes[i] == b':' && bytes[i + 1] == b':' {
                let cast_start = i + 2;
                let mut cast_end = cast_start;
                while cast_end < bytes.len()
                    && (bytes[cast_end].is_ascii_alphanumeric() || bytes[cast_end] == b'_')
                {
                    cast_end += 1;
                }
                let cast = sql[cast_start..cast_end].to_ascii_lowercase();
                match cast.as_str() {
                    "uuid" | "jsonb" | "boolean" | "timestamptz" | "text" => {
                        out.push_str(param);
                        i = cast_end;
                        continue;
                    }
                    "int" | "integer" | "bigint" | "smallint" => {
                        out.push_str("CAST(");
                        out.push_str(param);
                        out.push_str(" AS INTEGER)");
                        i = cast_end;
                        continue;
                    }
                    _ => {}
                }
            }
            out.push_str(param);
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn strip_bare_type_casts(sql: &str) -> String {
    let mut s = sql.to_owned();
    for cast in ["::boolean", "::jsonb", "::uuid", "::timestamptz", "::text"] {
        while let Some(idx) = find_ci(&s, cast) {
            s = format!("{}{}", &s[..idx], &s[idx + cast.len()..]);
        }
    }
    rewrite_paren_int_casts(&s)
}

fn rewrite_paren_int_casts(sql: &str) -> String {
    let mut s = sql.to_owned();
    loop {
        let lower = s.to_ascii_lowercase();
        let cast_at = ["::bigint", "::integer", "::smallint", "::int"]
            .iter()
            .filter_map(|c| lower.find(c).map(|i| (i, c.len())))
            .min_by_key(|(i, _)| *i);
        let Some((idx, cast_len)) = cast_at else {
            break;
        };
        if idx == 0 || s.as_bytes()[idx - 1] != b')' {
            s = format!("{}{}", &s[..idx], &s[idx + cast_len..]);
            continue;
        }
        let Some(open) = find_open_paren_before(&s, idx - 1) else {
            s = format!("{}{}", &s[..idx], &s[idx + cast_len..]);
            continue;
        };
        let expr = &s[open..idx];
        let replacement = format!("CAST({expr} AS INTEGER)");
        s = format!("{}{replacement}{}", &s[..open], &s[idx + cast_len..]);
    }
    s
}

fn find_open_paren_before(s: &str, close_idx: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.get(close_idx) != Some(&b')') {
        return None;
    }
    let mut depth = 0i32;
    let mut in_single = false;
    let mut i = close_idx;
    loop {
        let c = bytes[i];
        if in_single {
            if c == b'\'' && (i == 0 || bytes[i - 1] != b'\'') {
                in_single = false;
            }
            if i == 0 {
                return None;
            }
            i -= 1;
            continue;
        }
        match c {
            b'\'' => in_single = true,
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        if i == 0 {
            return None;
        }
        i -= 1;
    }
}

fn rewrite_now(sql: &str) -> String {
    let mut s = sql.to_owned();
    let replacement = "strftime('%Y-%m-%dT%H:%M:%fZ','now')";
    while let Some(idx) = find_ci_word(&s, "now()") {
        s = format!("{}{replacement}{}", &s[..idx], &s[idx + 5..]);
    }
    s
}

fn rewrite_bool_literals(sql: &str) -> String {
    let mut s = sql.to_owned();
    s = replace_word_ci(&s, "true", "1");
    replace_word_ci(&s, "false", "0")
}

fn strip_trailing_cast(expr: &str, ty: &str) -> Option<String> {
    let t = expr.trim_end();
    let suffix = format!("::{ty}");
    t.len()
        .checked_sub(suffix.len())
        .filter(|&start| t[start..].eq_ignore_ascii_case(&suffix))
        .map(|start| t[..start].trim_end().to_owned())
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    hay.to_ascii_lowercase().find(&needle.to_ascii_lowercase())
}

fn find_ci_word(hay: &str, needle: &str) -> Option<usize> {
    let lower = hay.to_ascii_lowercase();
    let n = needle.to_ascii_lowercase();
    let mut search = 0;
    while let Some(rel) = lower[search..].find(&n) {
        let abs = search + rel;
        let before_ok = abs == 0
            || (!hay.as_bytes()[abs - 1].is_ascii_alphanumeric()
                && hay.as_bytes()[abs - 1] != b'_');
        let after = abs + n.len();
        let after_ok = after >= hay.len()
            || (!hay.as_bytes()[after].is_ascii_alphanumeric() && hay.as_bytes()[after] != b'_');
        if before_ok && after_ok {
            return Some(abs);
        }
        search = abs + 1;
    }
    None
}

fn replace_word_ci(sql: &str, word: &str, with: &str) -> String {
    let mut s = sql.to_owned();
    while let Some(idx) = find_ci_word(&s, word) {
        s = format!("{}{with}{}", &s[..idx], &s[idx + word.len()..]);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_select_to_jsonb_alias_from_user_get() {
        let sql = "SELECT to_jsonb(u) FROM metadata_users u WHERE u.id = $1::uuid";
        let out = rewrite_pg_sql_for_sqlite(sql);
        assert_eq!(out.mode, RewriteMode::RowObject);
        assert!(
            out.sql.contains("SELECT u.* FROM metadata_users u"),
            "{}",
            out.sql
        );
        assert!(out.sql.contains("$1"), "{}", out.sql);
        assert!(!out.sql.contains("::uuid"), "{}", out.sql);
        assert!(!out.sql.contains("to_jsonb"), "{}", out.sql);
    }

    #[test]
    fn unwraps_cte_insert_from_user_create() {
        let sql = "WITH inserted AS (
                     INSERT INTO metadata_users (name, email, email_verified, image, role)
                     VALUES ($1, $2, COALESCE($3::boolean, false), $4, $5)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted";
        let out = rewrite_pg_sql_for_sqlite(sql);
        assert_eq!(out.mode, RewriteMode::RowObject);
        assert!(
            out.sql
                .trim_start()
                .starts_with("INSERT INTO metadata_users"),
            "{}",
            out.sql
        );
        assert!(out.sql.contains("RETURNING *"), "{}", out.sql);
        assert!(!out.sql.contains("WITH inserted"), "{}", out.sql);
        assert!(!out.sql.contains("to_jsonb"), "{}", out.sql);
        assert!(out.sql.contains("COALESCE($3, 0)"), "{}", out.sql);
    }

    #[test]
    fn unwraps_cte_update_and_rewrites_now() {
        let sql = "WITH updated AS (
                     UPDATE metadata_users
                     SET admin_since = $2::timestamptz, updated_at = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated";
        let out = rewrite_pg_sql_for_sqlite(sql);
        assert!(out.sql.contains("strftime"), "{}", out.sql);
        assert!(!out.sql.contains("now()"), "{}", out.sql);
        assert!(!out.sql.contains("::timestamptz"), "{}", out.sql);
        assert!(!out.sql.contains("::uuid"), "{}", out.sql);
    }

    #[test]
    fn exists_to_jsonb_is_a_boolean_scalar() {
        let sql = "SELECT to_jsonb(EXISTS (SELECT 1 FROM metadata_resources WHERE name = $1))";
        let out = rewrite_pg_sql_for_sqlite(sql);
        assert_eq!(out.mode, RewriteMode::ScalarBool);
        assert!(
            out.sql.to_ascii_lowercase().starts_with("select exists"),
            "{}",
            out.sql
        );
        assert!(!out.sql.contains("to_jsonb"), "{}", out.sql);
    }

    #[test]
    fn count_to_jsonb_stays_a_json_scalar() {
        let sql = "SELECT to_jsonb(count(*)) FROM metadata_resources";
        let out = rewrite_pg_sql_for_sqlite(sql);
        assert_eq!(out.mode, RewriteMode::ScalarJson);
        assert!(
            out.sql.to_ascii_lowercase().contains("count(*)"),
            "{}",
            out.sql
        );
    }

    #[test]
    fn returning_to_jsonb_id_becomes_scalar() {
        let sql = "DELETE FROM metadata_users WHERE id = $1::uuid RETURNING to_jsonb(id)";
        let out = rewrite_pg_sql_for_sqlite(sql);
        assert_eq!(out.mode, RewriteMode::ScalarJson);
        assert!(out.sql.contains("RETURNING id"), "{}", out.sql);
        assert!(!out.sql.contains("to_jsonb"), "{}", out.sql);
    }

    #[test]
    fn rewrites_imports_unnest_shape() {
        let sql = "INSERT INTO metadata_csv_import_rows (import_id, row_index, payload)
SELECT $1::uuid, (e->>'idx')::int, e->'payload'
FROM jsonb_array_elements($2::jsonb) AS e
ORDER BY (e->>'idx')::int
RETURNING to_jsonb(id)";
        let out = rewrite_pg_sql_for_sqlite(sql);
        assert!(out.sql.contains("json_each"), "{}", out.sql);
        assert!(out.sql.contains("e.value"), "{}", out.sql);
        assert!(!out.sql.contains("jsonb_array_elements"), "{}", out.sql);
        assert_eq!(out.mode, RewriteMode::ScalarJson);
    }
}
