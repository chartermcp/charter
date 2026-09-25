//! Turn an HTTP request into the binds the `/v1` statement expects.

use base64::Engine;
use sha2::Digest;
use uuid::Uuid;

/// Why a request never becomes a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// Path is not `/{resource}` or `/{resource}/{id}`.
    BadPath,
    /// Method is not a record verb.
    BadMethod,
    /// A query value is not usable as a bind.
    BadQuery(&'static str),
    /// No `Authorization: Bearer` credential.
    Unauthorized,
}

/// Binds for one `/v1` statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binds {
    /// Resource name from the path (`$1`).
    pub resource: String,
    /// Record id when the path names one.
    pub record_id: Option<Uuid>,
    /// Permission action (`read`, `create`, `update`, `delete`).
    pub action: &'static str,
    /// SHA-256 of the bearer token, base64url without padding.
    ///
    /// Matches `metadata_api_keys.token_hash`.
    pub token_hash: String,
    /// `_limit` bind. Defaults to 100.
    pub limit: i64,
    /// `_offset` bind. Defaults to 0.
    pub offset: i64,
}

/// Parse `method`, `path` (prefix `/v1` optional), `query`, and `authorization`.
///
/// # Errors
///
/// Returns [`ParseError`] for a bad path, method, query, or a missing bearer token.
pub(crate) fn parse(
    method: &str,
    path: &str,
    query: &str,
    authorization: Option<&str>,
) -> Result<Binds, ParseError> {
    let action = action_for(method).ok_or(ParseError::BadMethod)?;
    let (resource, record_id) = split_path(path)?;
    if resource.is_empty() || resource == "import" {
        return Err(ParseError::BadPath);
    }
    let (limit, offset) = query_binds(query)?;
    let token_hash = bearer_hash(authorization).ok_or(ParseError::Unauthorized)?;
    Ok(Binds {
        resource,
        record_id,
        action,
        token_hash,
        limit,
        offset,
    })
}

fn action_for(method: &str) -> Option<&'static str> {
    match method {
        "GET" | "HEAD" => Some("read"),
        "POST" => Some("create"),
        "PUT" | "PATCH" => Some("update"),
        "DELETE" => Some("delete"),
        _ => None,
    }
}

fn split_path(path: &str) -> Result<(String, Option<Uuid>), ParseError> {
    let path = path.split('?').next().unwrap_or(path).trim_matches('/');
    let path = path.strip_prefix("v1/").unwrap_or(path);
    let mut parts = path.split('/');
    let resource = parts.next().unwrap_or("").to_owned();
    if resource.is_empty() {
        return Err(ParseError::BadPath);
    }
    let record_id = match parts.next() {
        None => None,
        Some("import") => return Err(ParseError::BadPath),
        Some(id) => Some(Uuid::parse_str(id).map_err(|_| ParseError::BadPath)?),
    };
    if parts.next().is_some() {
        return Err(ParseError::BadPath);
    }
    Ok((resource, record_id))
}

fn query_binds(query: &str) -> Result<(i64, i64), ParseError> {
    let mut limit = 100_i64;
    let mut offset = 0_i64;
    if query.is_empty() {
        return Ok((limit, offset));
    }
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "_limit" => limit = parse_i64(value, "_limit")?,
            "_offset" => offset = parse_i64(value, "_offset")?,
            "_sort" => {
                if value.is_empty() {
                    return Err(ParseError::BadQuery("_sort"));
                }
            }
            _ => return Err(ParseError::BadQuery("filter")),
        }
    }
    if !(1..=1000).contains(&limit) {
        return Err(ParseError::BadQuery("_limit"));
    }
    if offset < 0 {
        return Err(ParseError::BadQuery("_offset"));
    }
    Ok((limit, offset))
}

fn parse_i64(value: &str, name: &'static str) -> Result<i64, ParseError> {
    value.parse().map_err(|_| ParseError::BadQuery(name))
}

fn bearer_hash(authorization: Option<&str>) -> Option<String> {
    let header = authorization?.strip_prefix("Bearer ")?;
    if header.is_empty() || header.contains(' ') {
        return None;
    }
    let digest = sha2::Sha256::digest(header.as_bytes());
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest))
}

#[cfg(test)]
mod tests {
    use super::{ParseError, parse};

    #[test]
    fn parses_a_list_request_into_binds() {
        let binds = parse(
            "GET",
            "/v1/widgets",
            "_limit=10&_offset=5",
            Some("Bearer secret-token"),
        )
        .expect("parse");
        assert_eq!(binds.resource, "widgets");
        assert_eq!(binds.action, "read");
        assert_eq!(binds.limit, 10);
        assert_eq!(binds.offset, 5);
        assert!(binds.record_id.is_none());
        assert_eq!(
            binds.token_hash,
            "kwu9xRtq7VwqVnj9bije56BeiktkPPwLRCfD77hsDZQ"
        );
    }

    #[test]
    fn missing_bearer_is_unauthorized() {
        let err = parse("GET", "/widgets", "", None).expect_err("unauthorized");
        assert_eq!(err, ParseError::Unauthorized);
    }

    #[test]
    fn bad_limit_fails_closed() {
        let err = parse("GET", "/widgets", "_limit=nope", Some("Bearer t")).expect_err("limit");
        assert_eq!(err, ParseError::BadQuery("_limit"));
    }

    #[test]
    fn unknown_query_key_fails_closed() {
        let err = parse("GET", "/widgets", "q=1", Some("Bearer t")).expect_err("query");
        assert_eq!(err, ParseError::BadQuery("filter"));
    }

    #[test]
    fn non_uuid_id_is_a_bad_path() {
        let err = parse("GET", "/widgets/not-a-uuid", "", Some("Bearer t")).expect_err("id");
        assert_eq!(err, ParseError::BadPath);
    }
}
