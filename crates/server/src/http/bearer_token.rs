//! `Authorization: Bearer` header parsing, shared by the data-plane
//! `Principal` and control-plane `AdminPrincipal` extractors. Splitting a
//! header string is the only thing those two share — see their own doc
//! comments for why credential resolution otherwise stays separate.

use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;

/// Extract a bearer token from the `Authorization` header, accepting a
/// `Bearer `/`bearer ` prefix; `None` if missing, non-ASCII, or empty.
pub(crate) fn parse(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let rest = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))?;
    let trimmed = rest.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers_with(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, value.parse().unwrap());
        headers
    }

    #[test]
    fn strips_bearer_prefix_case_insensitively() {
        assert_eq!(parse(&headers_with("Bearer abc")).as_deref(), Some("abc"));
        assert_eq!(parse(&headers_with("bearer abc")).as_deref(), Some("abc"));
    }

    #[test]
    fn trims_surrounding_whitespace() {
        assert_eq!(
            parse(&headers_with("Bearer  abc  ")).as_deref(),
            Some("abc")
        );
    }

    #[test]
    fn rejects_missing_prefix_or_empty_token() {
        assert_eq!(parse(&HeaderMap::new()), None);
        assert_eq!(parse(&headers_with("Bearer ")), None);
        assert_eq!(parse(&headers_with("Basic abc")), None);
    }
}
