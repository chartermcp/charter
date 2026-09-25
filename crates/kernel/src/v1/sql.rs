//! Shape of the single SQL statement the runtime will run per `/v1` request.
//!
//! Auth material that cannot be expressed in SQL (signed session cookies) is
//! resolved first into bind parameters (`$role`, optional `$user_id`). Bearer
//! API keys can join `metadata_api_keys` inside the same statement once that
//! path is wired. Everything else — resource existence, enabled/read-only,
//! `(role, action)` permission, field projection, row filters, and the data
//! rows — belongs in **one** Postgres round-trip.

/// Illustrative `SELECT` for `GET /v1/{resource}`.
///
/// Placeholders:
/// - `$1` resource name
/// - `$2` role (from the credential pre-step, or `"anonymous"`)
/// - `$3` action (`read` / `create` / …)
///
/// The data table name is registry-driven and cannot be a bind parameter; the
/// runtime will whitelist it from `metadata_resources.name` (same rule as
/// today's `safe_table_name`) before interpolating. Filters, sort, limit, and
/// offset append as additional binds once query parsing lands here.
///
/// Not executed by the scaffold service.
pub const LIST_SQL_SKETCH: &str = r#"
SELECT
    r.id,
    r.created_at,
    r.updated_at,
    r.data,
    res.name          AS resource_name,
    perm.fields       AS allowed_fields,
    perm.filters      AS row_filters
FROM metadata_resources AS res
INNER JOIN metadata_permissions AS perm
    ON perm.resource_id = res.id
   AND perm.role = $2
   AND perm.action = $3
INNER JOIN "{data_table}" AS r
    ON r.deleted_at IS NULL
WHERE res.name = $1
  AND res.enabled = true
-- AND <permission row filters, bound>
-- ORDER BY / LIMIT / OFFSET
"#;

#[cfg(test)]
mod tests {
    use super::LIST_SQL_SKETCH;

    #[test]
    fn list_sketch_joins_registry_permissions_and_data() {
        assert!(LIST_SQL_SKETCH.contains("metadata_resources"));
        assert!(LIST_SQL_SKETCH.contains("metadata_permissions"));
        assert!(LIST_SQL_SKETCH.contains("{data_table}"));
        assert!(LIST_SQL_SKETCH.contains("perm.role = $2"));
        assert!(LIST_SQL_SKETCH.contains("perm.action = $3"));
    }
}
