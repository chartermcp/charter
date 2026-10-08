//! Run the joined read statement and map rows to JSON:API.

use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::db::safe_table_name;
use crate::v1::parse::{Binds, Credential};
use crate::{Dialect, Pool};

/// One row of the joined read statement.
pub(crate) struct ListedRow {
    /// Record id, when the permission join produced a data row.
    pub id: Option<String>,
    /// `data` column as JSON text.
    pub data: Option<String>,
    /// Permission `fields` array as JSON text.
    pub fields: Option<String>,
}

/// JSON:API collection document for `resource`.
#[must_use]
pub(crate) fn rows_to_jsonapi(resource: &str, rows: &[ListedRow]) -> Value {
    let data: Vec<Value> = rows
        .iter()
        .filter_map(|row| resource_object(resource, row))
        .collect();
    json!({ "data": data })
}

/// JSON:API resource document for one row.
#[must_use]
pub(crate) fn row_to_jsonapi(resource: &str, row: &ListedRow) -> Option<Value> {
    resource_object(resource, row).map(|data| json!({ "data": data }))
}

fn resource_object(resource: &str, row: &ListedRow) -> Option<Value> {
    let id = row.id.as_ref()?;
    Some(json!({
        "type": resource,
        "id": id,
        "attributes": project_attributes(row.data.as_deref(), row.fields.as_deref()),
    }))
}

/// Keep only attribute keys named in the permission `fields` array.
///
/// A missing or non-array value yields no attributes.
fn project_attributes(data: Option<&str>, fields: Option<&str>) -> Value {
    let Value::Object(map) = data
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_else(|| json!({}))
    else {
        return json!({});
    };
    let allowed = fields
        .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
        .unwrap_or_default();
    let mut projected = Map::new();
    for name in allowed {
        if let Some(value) = map.get(&name) {
            projected.insert(name, value.clone());
        }
    }
    Value::Object(projected)
}

/// Outcome of the read statement.
pub(crate) enum ReadOutcome {
    /// Resource name is not in the registry.
    NotFound,
    /// Bearer token does not match an enabled, unbanned key.
    Unauthenticated,
    /// Resource exists and this key's role has no `read` permission.
    Forbidden,
    /// Matching document, possibly an empty collection.
    Ok(Value),
}

/// Read `binds.resource` in one statement.
///
/// A path id fetches one record. Otherwise the statement lists rows.
///
/// # Errors
///
/// Returns the driver error when the statement fails.
pub(crate) async fn execute_read(pool: &Pool, binds: &Binds) -> Result<ReadOutcome, sqlx::Error> {
    let table = safe_table_name(&binds.resource);
    let by_id = binds.record_id.is_some();
    let sql = match &binds.credential {
        Credential::ApiKeyHash(_) => api_key_read_sql(pool.dialect(), &table, by_id),
        Credential::AccessToken { .. } => access_token_read_sql(pool.dialect(), &table, by_id),
    };
    let rows = match fetch(pool, &sql, binds).await {
        Ok(rows) => rows,
        Err(err) if missing_relation(&err) => return Ok(ReadOutcome::NotFound),
        Err(err) => return Err(err),
    };
    if rows.is_empty() {
        return Ok(ReadOutcome::NotFound);
    }
    if rows.iter().all(|row| row.authenticated == 0) {
        return Ok(ReadOutcome::Unauthenticated);
    }
    if rows.iter().all(|row| row.allowed == 0) {
        return Ok(ReadOutcome::Forbidden);
    }
    let listed = rows
        .into_iter()
        .filter(|row| row.allowed != 0)
        .map(|row| ListedRow {
            id: row.id.map(|id| id.to_string()),
            data: row.data,
            fields: row.fields,
        })
        .collect::<Vec<_>>();
    if by_id {
        let Some(row) = listed.iter().find(|row| row.id.is_some()) else {
            return Ok(ReadOutcome::NotFound);
        };
        return Ok(
            row_to_jsonapi(&binds.resource, row).map_or(ReadOutcome::NotFound, ReadOutcome::Ok)
        );
    }
    Ok(ReadOutcome::Ok(rows_to_jsonapi(&binds.resource, &listed)))
}

async fn fetch(pool: &Pool, sql: &str, binds: &Binds) -> Result<Vec<Row>, sqlx::Error> {
    match (&binds.credential, pool) {
        (Credential::ApiKeyHash(token_hash), Pool::Postgres(pg)) => {
            let query = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql.to_owned()))
                .bind(&binds.resource)
                .bind(token_hash)
                .bind(binds.action)
                .bind(binds.limit)
                .bind(binds.offset);
            bind_id(query, binds.record_id).fetch_all(pg).await
        }
        (Credential::ApiKeyHash(token_hash), Pool::Sqlite(sqlite)) => {
            let query = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql.to_owned()))
                .bind(&binds.resource)
                .bind(token_hash)
                .bind(binds.action)
                .bind(binds.limit)
                .bind(binds.offset);
            bind_id_text(query, binds.record_id).fetch_all(sqlite).await
        }
        (
            Credential::AccessToken {
                user_id,
                role,
                token_version,
                kid,
            },
            Pool::Postgres(pg),
        ) => {
            let query = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql.to_owned()))
                .bind(&binds.resource)
                .bind(user_id)
                .bind(token_version)
                .bind(kid)
                .bind(role)
                .bind(binds.action)
                .bind(binds.limit)
                .bind(binds.offset);
            bind_id(query, binds.record_id).fetch_all(pg).await
        }
        (
            Credential::AccessToken {
                user_id,
                role,
                token_version,
                kid,
            },
            Pool::Sqlite(sqlite),
        ) => {
            let kid_text = kid.map(|id| id.to_string());
            let query = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql.to_owned()))
                .bind(&binds.resource)
                .bind(user_id.to_string())
                .bind(token_version)
                .bind(kid_text)
                .bind(role)
                .bind(binds.action)
                .bind(binds.limit)
                .bind(binds.offset);
            bind_id_text(query, binds.record_id).fetch_all(sqlite).await
        }
    }
}

fn bind_id(
    query: sqlx::query::QueryAs<'_, sqlx::Postgres, Row, sqlx::postgres::PgArguments>,
    id: Option<Uuid>,
) -> sqlx::query::QueryAs<'_, sqlx::Postgres, Row, sqlx::postgres::PgArguments> {
    match id {
        Some(id) => query.bind(id),
        None => query,
    }
}

fn bind_id_text(
    query: sqlx::query::QueryAs<'_, sqlx::Sqlite, Row, sqlx::sqlite::SqliteArguments>,
    id: Option<Uuid>,
) -> sqlx::query::QueryAs<'_, sqlx::Sqlite, Row, sqlx::sqlite::SqliteArguments> {
    match id {
        Some(id) => query.bind(id),
        None => query,
    }
}

/// A resource name that was never provisioned has no data table. That is a 404,
/// not a broken query.
fn missing_relation(err: &sqlx::Error) -> bool {
    let sqlx::Error::Database(db) = err else {
        return false;
    };
    db.code().as_deref() == Some("42P01") || db.message().contains("no such table")
}

fn api_key_read_sql(dialect: Dialect, table: &str, by_id: bool) -> String {
    let (data_cast, fields_cast, enabled, banned_false, now, p1, p2, p3, p4, p5, id_pred) =
        match dialect {
            Dialect::Postgres => (
                "r.data::text",
                "perm.fields::text",
                "true",
                "false",
                "now()",
                "$1",
                "$2",
                "$3",
                "$4",
                "$5",
                if by_id { "AND r.id = $6::uuid" } else { "" },
            ),
            Dialect::Sqlite => (
                "CAST(r.data AS TEXT)",
                "CAST(perm.fields AS TEXT)",
                "1",
                "0",
                "strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                "?1",
                "?2",
                "?3",
                "?4",
                "?5",
                if by_id { "AND r.id = ?6" } else { "" },
            ),
        };
    format!(
        r#"
SELECT
    CASE WHEN api_key.id IS NOT NULL AND usr.id IS NOT NULL THEN 1 ELSE 0 END AS authenticated,
    CASE WHEN perm.role IS NOT NULL THEN 1 ELSE 0 END AS allowed,
    r.id AS id,
    {data_cast} AS data,
    {fields_cast} AS fields
FROM metadata_resources AS res
LEFT JOIN metadata_api_keys AS api_key
    ON api_key.token_hash = {p2}
   AND api_key.enabled = {enabled}
   AND (api_key.expires_at IS NULL OR api_key.expires_at > {now})
LEFT JOIN metadata_users AS usr
    ON usr.id = api_key.user_id
   AND COALESCE(usr.banned, {banned_false}) = {banned_false}
LEFT JOIN metadata_permissions AS perm
    ON perm.resource_id = res.id
   AND perm.action = {p3}
   AND perm.role = usr.role
   AND api_key.id IS NOT NULL
LEFT JOIN "{table}" AS r
    ON perm.role IS NOT NULL
   AND r.deleted_at IS NULL
   {id_pred}
WHERE res.name = {p1}
  AND res.enabled = {enabled}
LIMIT {p4} OFFSET {p5}
"#
    )
}

fn access_token_read_sql(dialect: Dialect, table: &str, by_id: bool) -> String {
    let (
        data_cast,
        fields_cast,
        enabled,
        banned_false,
        now,
        p_res,
        p_user,
        p_tv,
        _p_kid,
        p_role,
        p_action,
        p_limit,
        p_offset,
        id_pred,
        kid_null,
        kid_cast,
    ) = match dialect {
        Dialect::Postgres => (
            "r.data::text",
            "perm.fields::text",
            "true",
            "false",
            "now()",
            "$1",
            "$2::uuid",
            "$3",
            "$4",
            "$5",
            "$6",
            "$7",
            "$8",
            if by_id { "AND r.id = $9::uuid" } else { "" },
            "$4::uuid IS NULL",
            "$4::uuid",
        ),
        Dialect::Sqlite => (
            "CAST(r.data AS TEXT)",
            "CAST(perm.fields AS TEXT)",
            "1",
            "0",
            "strftime('%Y-%m-%dT%H:%M:%fZ','now')",
            "?1",
            "?2",
            "?3",
            "?4",
            "?5",
            "?6",
            "?7",
            "?8",
            if by_id { "AND r.id = ?9" } else { "" },
            "?4 IS NULL",
            "?4",
        ),
    };
    format!(
        r#"
SELECT
    CASE WHEN usr.id IS NOT NULL AND ({kid_null} OR api_key.id IS NOT NULL) THEN 1 ELSE 0 END AS authenticated,
    CASE WHEN perm.role IS NOT NULL THEN 1 ELSE 0 END AS allowed,
    r.id AS id,
    {data_cast} AS data,
    {fields_cast} AS fields
FROM metadata_resources AS res
LEFT JOIN metadata_users AS usr
    ON usr.id = {p_user}
   AND usr.token_version = {p_tv}
   AND COALESCE(usr.banned, {banned_false}) = {banned_false}
LEFT JOIN metadata_api_keys AS api_key
    ON NOT ({kid_null})
   AND api_key.id = {kid_cast}
   AND api_key.enabled = {enabled}
   AND (api_key.expires_at IS NULL OR api_key.expires_at > {now})
LEFT JOIN metadata_permissions AS perm
    ON perm.resource_id = res.id
   AND perm.action = {p_action}
   AND perm.role = {p_role}
   AND usr.id IS NOT NULL
   AND ({kid_null} OR api_key.id IS NOT NULL)
LEFT JOIN "{table}" AS r
    ON perm.role IS NOT NULL
   AND r.deleted_at IS NULL
   {id_pred}
WHERE res.name = {p_res}
  AND res.enabled = {enabled}
LIMIT {p_limit} OFFSET {p_offset}
"#
    )
}

#[derive(sqlx::FromRow)]
struct Row {
    authenticated: i32,
    allowed: i32,
    id: Option<Uuid>,
    data: Option<String>,
    fields: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{ListedRow, access_token_read_sql, api_key_read_sql, rows_to_jsonapi};
    use crate::Dialect;

    #[test]
    fn maps_rows_to_a_jsonapi_collection() {
        let body = rows_to_jsonapi(
            "widgets",
            &[ListedRow {
                id: Some("abc".into()),
                data: Some(r#"{"name":"a","secret":"x"}"#.into()),
                fields: Some(r#"["name"]"#.into()),
            }],
        );
        assert_eq!(body["data"][0]["type"], "widgets");
        assert_eq!(body["data"][0]["id"], "abc");
        assert_eq!(body["data"][0]["attributes"]["name"], "a");
        assert!(body["data"][0]["attributes"].get("secret").is_none());
    }

    #[test]
    fn api_key_sql_matches_the_key_to_its_role() {
        let sql = api_key_read_sql(Dialect::Postgres, "widgets", true);
        assert!(sql.contains("perm.role = usr.role"));
        assert!(sql.contains("api_key.token_hash = $2"));
        assert!(sql.contains("r.id = $6::uuid"));
        assert!(sql.contains("\"widgets\""));
    }

    #[test]
    fn access_token_sql_checks_token_version_and_bound_role() {
        let sql = access_token_read_sql(Dialect::Postgres, "widgets", false);
        assert!(sql.contains("usr.token_version = $3"));
        assert!(sql.contains("perm.role = $5"));
        assert!(sql.contains("api_key.id = $4::uuid"));
    }
}
