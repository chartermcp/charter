//! Pure request-header parsing shared by the native server and the Worker.

use http::HeaderMap;
use http::header::AUTHORIZATION;

/// Extract a bearer token from the `Authorization` header.
///
/// Accepts a `Bearer ` or `bearer ` prefix, trims surrounding whitespace, and
/// returns `None` for a missing, non-ASCII, or empty token. Operates on a bare
/// [`HeaderMap`] so it works in any runtime — axum on the native server or the
/// Workers `Request` on wasm.
pub fn bearer_token(headers: &HeaderMap) -> Option<String> {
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

    fn map(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(AUTHORIZATION, value.parse().unwrap());
        h
    }

    #[test]
    fn extracts_bearer() {
        assert_eq!(
            bearer_token(&map("Bearer abc123")).as_deref(),
            Some("abc123")
        );
    }

    #[test]
    fn accepts_lowercase_scheme_and_trims() {
        assert_eq!(bearer_token(&map("bearer   abc  ")).as_deref(), Some("abc"));
    }

    #[test]
    fn rejects_missing_and_empty() {
        assert_eq!(bearer_token(&HeaderMap::new()), None);
        assert_eq!(bearer_token(&map("Bearer ")), None);
        assert_eq!(bearer_token(&map("Basic abc")), None);
    }
}
