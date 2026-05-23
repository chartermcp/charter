//! Reusable validation checks. Each returns `Ok(())` on success and
//! `Err((code, message))` on failure, so they slot directly into
//! [`Validator::check`](crate::Validator::check).

/// Reject the empty string and strings that are only whitespace.
pub fn required_str(value: &str) -> Result<(), (&'static str, String)> {
    if value.trim().is_empty() {
        Err(("required", "must not be empty".to_owned()))
    } else {
        Ok(())
    }
}

pub fn min_length(value: &str, min: usize) -> Result<(), (&'static str, String)> {
    if value.chars().count() < min {
        Err(("min_length", format!("must be at least {min} characters")))
    } else {
        Ok(())
    }
}

pub fn max_length(value: &str, max: usize) -> Result<(), (&'static str, String)> {
    if value.chars().count() > max {
        Err(("max_length", format!("must be at most {max} characters")))
    } else {
        Ok(())
    }
}

/// Postgres-friendly identifier: starts with letter or underscore, followed
/// by letters, digits, or underscores. Used for resource/field/role names.
pub fn identifier(value: &str) -> Result<(), (&'static str, String)> {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return Err(("required", "must not be empty".to_owned()));
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err((
            "invalid_identifier",
            "must start with a letter or underscore".to_owned(),
        ));
    }
    for ch in chars {
        if !(ch.is_ascii_alphanumeric() || ch == '_') {
            return Err((
                "invalid_identifier",
                format!(
                    "contains invalid character `{ch}`; only letters, digits, and underscores are allowed"
                ),
            ));
        }
    }
    Ok(())
}

/// Require an `http://` or `https://` URL. The intent is "looks like an HTTP
/// URL we'd POST a webhook to" — not full RFC 3986 parsing. Pair this with a
/// runtime SSRF guard before actually dispatching.
pub fn http_url(value: &str) -> Result<(), (&'static str, String)> {
    let lower = value.trim();
    let lc = lower.to_ascii_lowercase();
    if !(lc.starts_with("http://") || lc.starts_with("https://")) {
        return Err((
            "invalid_url",
            "must start with http:// or https://".to_owned(),
        ));
    }
    let scheme_end = if lc.starts_with("https://") { 8 } else { 7 };
    #[allow(clippy::string_slice)] // invariant: scheme prefix is ASCII (checked above)
    let host_etc = &lower[scheme_end..];
    if host_etc.is_empty() {
        return Err(("invalid_url", "missing host".to_owned()));
    }
    if host_etc.contains(' ') || host_etc.contains('\t') {
        return Err(("invalid_url", "must not contain whitespace".to_owned()));
    }
    Ok(())
}

/// Require that `value` matches one of `allowed`. The error lists the full
/// allowed set so clients can correct the request without a docs lookup.
pub fn one_of(value: &str, allowed: &[&str]) -> Result<(), (&'static str, String)> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err((
            "invalid_value",
            format!("must be one of: {}", allowed.join(", ")),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifier_accepts_valid() {
        assert!(identifier("posts").is_ok());
        assert!(identifier("_users").is_ok());
        assert!(identifier("a_b_2").is_ok());
    }

    #[test]
    fn identifier_rejects_invalid() {
        assert!(identifier("").is_err());
        assert!(identifier("1posts").is_err());
        assert!(identifier("posts-table").is_err());
        assert!(identifier("posts.table").is_err());
        assert!(identifier("posts table").is_err());
    }

    #[test]
    fn http_url_accepts_valid() {
        assert!(http_url("https://hooks.example.com/x").is_ok());
        assert!(http_url("http://localhost:8080/").is_ok());
    }

    #[test]
    fn http_url_rejects_invalid() {
        assert!(http_url("ftp://x.com").is_err());
        assert!(http_url("https://").is_err());
        assert!(http_url("not a url").is_err());
    }

    #[test]
    fn one_of_works() {
        assert!(one_of("read", &["create", "read"]).is_ok());
        assert!(one_of("nope", &["create", "read"]).is_err());
    }
}
