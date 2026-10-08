//! Turn an HTTP request into the binds the `/v1` statement expects.

use base64::Engine;
use sha2::Digest;
use uuid::Uuid;

use crate::access_token::{self, AccessTokenError};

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
    /// Bearer looked like a PASETO but failed verification or expired.
    InvalidAccessToken,
}

/// How the caller authenticated for the one-SQL Runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    /// SHA-256 of an opaque `crt_` API key (legacy / migration path).
    ApiKeyHash(String),
    /// Verified PASETO access token claims.
    AccessToken {
        user_id: Uuid,
        role: String,
        token_version: i64,
        kid: Option<Uuid>,
    },
}

/// Binds for one `/v1` statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binds {
    /// Resource name from the path.
    pub resource: String,
    /// Record id when the path names one.
    pub record_id: Option<Uuid>,
    /// Permission action (`read`, `create`, `update`, `delete`).
    pub action: &'static str,
    /// Verified credential material for the statement.
    pub credential: Credential,
    /// `_limit` bind. Defaults to 100.
    pub limit: i64,
    /// `_offset` bind. Defaults to 0.
    pub offset: i64,
}

/// Parse `method`, `path` (prefix `/v1` optional), `query`, and `authorization`.
///
/// `token_key` verifies PASETO v4.local bearers. Opaque `crt_` keys are hashed
/// only (lookup happens inside the SQL statement).
///
/// # Errors
///
/// Returns [`ParseError`] for a bad path, method, query, missing bearer, or
/// invalid/expired access token.
pub(crate) fn parse(
    method: &str,
    path: &str,
    query: &str,
    authorization: Option<&str>,
    token_key: &[u8; 32],
) -> Result<Binds, ParseError> {
    let action = action_for(method).ok_or(ParseError::BadMethod)?;
    let (resource, record_id) = split_path(path)?;
    if resource.is_empty() || resource == "import" {
        return Err(ParseError::BadPath);
    }
    let (limit, offset) = query_binds(query)?;
    let credential = parse_credential(authorization, token_key)?;
    Ok(Binds {
        resource,
        record_id,
        action,
        credential,
        limit,
        offset,
    })
}

fn parse_credential(
    authorization: Option<&str>,
    token_key: &[u8; 32],
) -> Result<Credential, ParseError> {
    let header = authorization
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| !token.is_empty() && !token.contains(' '))
        .ok_or(ParseError::Unauthorized)?;

    if access_token::looks_like_access_token(header) {
        let key = access_token::key_from_bytes(token_key.as_slice())
            .map_err(|_| ParseError::InvalidAccessToken)?;
        let claims = access_token::verify(&key, header).map_err(|err| match err {
            AccessTokenError::Expired | AccessTokenError::Invalid | AccessTokenError::Malformed => {
                ParseError::InvalidAccessToken
            }
        })?;
        let role = claims
            .role
            .filter(|role| !role.trim().is_empty())
            .ok_or(ParseError::InvalidAccessToken)?;
        return Ok(Credential::AccessToken {
            user_id: claims.user_id,
            role,
            token_version: claims.token_version,
            kid: claims.kid,
        });
    }

    Ok(Credential::ApiKeyHash(hash_bearer(header)))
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

fn hash_bearer(plaintext: &str) -> String {
    let digest = sha2::Sha256::digest(plaintext.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pasetors::version4::V4;

    use super::{Credential, ParseError, parse};
    use crate::access_token::{AuthMethodClaim, MintInput, derive_token_key, mint};

    fn zero_key() -> [u8; 32] {
        derive_token_key(b"test-parse-key")
    }

    #[test]
    fn parses_a_list_request_into_api_key_binds() {
        let binds = parse(
            "GET",
            "/v1/widgets",
            "_limit=10&_offset=5",
            Some("Bearer secret-token"),
            &zero_key(),
        )
        .expect("parse");
        assert_eq!(binds.resource, "widgets");
        assert_eq!(binds.action, "read");
        assert_eq!(binds.limit, 10);
        assert_eq!(binds.offset, 5);
        assert!(binds.record_id.is_none());
        assert!(matches!(
            binds.credential,
            Credential::ApiKeyHash(ref hash)
                if hash == "kwu9xRtq7VwqVnj9bije56BeiktkPPwLRCfD77hsDZQ"
        ));
    }

    #[test]
    fn parses_a_paseto_bearer_into_access_token_binds() {
        let raw = zero_key();
        let key = pasetors::keys::SymmetricKey::<V4>::from(raw.as_slice()).unwrap();
        let token = mint(
            &key,
            Duration::from_secs(60),
            &MintInput {
                user_id: uuid::Uuid::nil(),
                role: Some("editor"),
                label: "Ada",
                token_version: 2,
                amr: AuthMethodClaim::ApiKey,
                kid: Some(uuid::Uuid::from_u128(9)),
                sid: None,
            },
        )
        .unwrap();
        let binds = parse(
            "GET",
            "/v1/widgets",
            "",
            Some(&format!("Bearer {token}")),
            &raw,
        )
        .expect("parse");
        match binds.credential {
            Credential::AccessToken {
                user_id,
                role,
                token_version,
                kid,
            } => {
                assert_eq!(user_id, uuid::Uuid::nil());
                assert_eq!(role, "editor");
                assert_eq!(token_version, 2);
                assert_eq!(kid, Some(uuid::Uuid::from_u128(9)));
            }
            Credential::ApiKeyHash(_) => panic!("expected access token binds"),
        }
    }

    #[test]
    fn missing_bearer_is_unauthorized() {
        let err = parse("GET", "/widgets", "", None, &zero_key()).expect_err("unauthorized");
        assert_eq!(err, ParseError::Unauthorized);
    }

    #[test]
    fn bad_limit_fails_closed() {
        let err = parse(
            "GET",
            "/widgets",
            "_limit=nope",
            Some("Bearer t"),
            &zero_key(),
        )
        .expect_err("limit");
        assert_eq!(err, ParseError::BadQuery("_limit"));
    }

    #[test]
    fn unknown_query_key_fails_closed() {
        let err =
            parse("GET", "/widgets", "q=1", Some("Bearer t"), &zero_key()).expect_err("query");
        assert_eq!(err, ParseError::BadQuery("filter"));
    }

    #[test]
    fn non_uuid_id_is_a_bad_path() {
        let err = parse(
            "GET",
            "/widgets/not-a-uuid",
            "",
            Some("Bearer t"),
            &zero_key(),
        )
        .expect_err("id");
        assert_eq!(err, ParseError::BadPath);
    }

    #[test]
    fn garbage_paseto_is_invalid() {
        let err = parse(
            "GET",
            "/widgets",
            "",
            Some("Bearer v4.local.not-a-real-token"),
            &zero_key(),
        )
        .expect_err("invalid");
        assert_eq!(err, ParseError::InvalidAccessToken);
    }
}
