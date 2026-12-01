//! Reusable validation checks. Each returns `Ok(())` on success and
//! `Err((code, message))` on failure, so they slot directly into
//! [`Validator::check`](crate::validation::Validator::check).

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

/// Reject any uppercase letter.
///
/// A resource's physical table name is derived by lowercasing its name, so
/// `Posts` and `posts` would share one table — two resources reading and
/// writing each other's rows, and either one's deletion dropping both.
pub fn lowercase(value: &str) -> Result<(), (&'static str, String)> {
    value
        .chars()
        .find(char::is_ascii_uppercase)
        .map_or(Ok(()), |upper| {
            Err((
                "not_lowercase",
                format!(
                    "must be lowercase; `{upper}` is not. The data table's name is lowercased, so \
                 two names differing only in case would share one table"
                ),
            ))
        })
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
    #[expect(clippy::string_slice)] // invariant: scheme prefix is ASCII (checked above)
    let host_etc = &lower[scheme_end..];
    if host_etc.is_empty() {
        return Err(("invalid_url", "missing host".to_owned()));
    }
    if host_etc.contains(' ') || host_etc.contains('\t') {
        return Err(("invalid_url", "must not contain whitespace".to_owned()));
    }
    Ok(())
}

/// Pragmatic email check — not full RFC 5322.
///
/// Requires a single `@`, a non-empty local part, and a domain with at least
/// one dot and non-empty labels (`foo@bar`/`foo@` rejected). Callers should
/// trim/lowercase first for case-insensitive uniqueness.
pub fn email(value: &str) -> Result<(), (&'static str, String)> {
    if value.is_empty() {
        return Err(("required", "must not be empty".to_owned()));
    }
    if value.chars().any(char::is_whitespace) {
        return Err(("invalid_email", "must not contain whitespace".to_owned()));
    }
    let Some((local, domain)) = value.split_once('@') else {
        return Err((
            "invalid_email",
            "must contain a local part and domain separated by @".to_owned(),
        ));
    };
    if local.is_empty() {
        return Err(("invalid_email", "missing local part before @".to_owned()));
    }
    if domain.is_empty() {
        return Err(("invalid_email", "missing domain after @".to_owned()));
    }
    if domain.contains('@') {
        return Err(("invalid_email", "must contain exactly one @".to_owned()));
    }
    if domain.starts_with('.') || domain.ends_with('.') {
        return Err((
            "invalid_email",
            "domain must not start or end with a dot".to_owned(),
        ));
    }
    let mut labels = domain.split('.');
    let mut label_count = 0;
    let mut last_label_len = 0;
    for label in labels.by_ref() {
        if label.is_empty() {
            return Err(("invalid_email", "domain has an empty label".to_owned()));
        }
        label_count += 1;
        last_label_len = label.chars().count();
    }
    if label_count < 2 {
        return Err((
            "invalid_email",
            "domain must include a top-level domain".to_owned(),
        ));
    }
    if last_label_len < 2 {
        return Err((
            "invalid_email",
            "top-level domain must be at least 2 characters".to_owned(),
        ));
    }
    Ok(())
}

/// Require that the JSON number `value` has no fractional component.
///
/// Accepts integer-valued floats (`3.0`) — what we reject is true non-integers
/// like `1.5`. Used to enforce `validations: [{ rule: integer }]` on numeric
/// resource fields.
pub fn integer(value: f64) -> Result<(), (&'static str, String)> {
    if value.is_finite() && value.fract() == 0.0 {
        Ok(())
    } else {
        Err(("not_integer", "must be an integer".to_owned()))
    }
}

/// Require `value >= min`.
pub fn min(value: f64, min: f64) -> Result<(), (&'static str, String)> {
    if value >= min {
        Ok(())
    } else {
        Err(("min", format!("must be at least {min}")))
    }
}

/// Require `value <= max`.
pub fn max(value: f64, max: f64) -> Result<(), (&'static str, String)> {
    if value <= max {
        Ok(())
    } else {
        Err(("max", format!("must be at most {max}")))
    }
}

/// Require that `value` matches the regular expression `pattern`.
///
/// `flags` is an optional string of Rust/`regex` crate flags; only `i`
/// (case-insensitive) is accepted today. Patterns longer than 256 characters
/// are rejected so a stored rule cannot force an expensive compile. Invalid
/// patterns fail closed with `invalid_rule` rather than matching everything.
pub fn pattern(value: &str, pattern: &str) -> Result<(), (&'static str, String)> {
    pattern_with_flags(value, pattern, None)
}

/// Like [`pattern`], with an optional `flags` string (`i` = case-insensitive).
pub fn pattern_with_flags(
    value: &str,
    pattern: &str,
    flags: Option<&str>,
) -> Result<(), (&'static str, String)> {
    const MAX_PATTERN: usize = 256;
    if pattern.chars().count() > MAX_PATTERN {
        return Err((
            "invalid_rule",
            "pattern is at most 256 characters".to_owned(),
        ));
    }
    let mut builder = regex::RegexBuilder::new(pattern);
    if let Some(flags) = flags {
        for flag in flags.chars() {
            match flag {
                'i' => {
                    builder.case_insensitive(true);
                }
                other => {
                    return Err((
                        "invalid_rule",
                        format!("unsupported pattern flag `{other}`; valid: i"),
                    ));
                }
            }
        }
    }
    let re = builder.build().map_err(|_| {
        (
            "invalid_rule",
            "must be a valid regular expression".to_owned(),
        )
    })?;
    if re.is_match(value) {
        Ok(())
    } else {
        Err(("pattern", format!("must match pattern `{pattern}`")))
    }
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
    fn lowercase_accepts_names_with_no_uppercase() {
        assert!(lowercase("posts").is_ok());
        assert!(lowercase("user_events_2").is_ok());
        assert!(lowercase("_internal").is_ok());
    }

    #[test]
    fn lowercase_rejects_any_uppercase_and_names_the_character() {
        let (code, message) = lowercase("Posts").expect_err("uppercase P");

        assert_eq!(code, "not_lowercase");
        assert!(message.contains('P'), "{message}");
    }

    #[test]
    fn lowercase_rejects_uppercase_anywhere_not_just_the_first_character() {
        assert!(lowercase("userEvents").is_err());
    }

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
    fn email_accepts_valid() {
        assert!(email("alice@example.com").is_ok());
        assert!(email("a.b+tag@sub.example.co").is_ok());
        assert!(email("x@y.io").is_ok());
    }

    #[test]
    fn email_rejects_invalid() {
        assert!(email("").is_err());
        assert!(email("jason@").is_err());
        assert!(email("@example.com").is_err());
        assert!(email("foo@bar").is_err());
        assert!(email("foo@bar.").is_err());
        assert!(email("foo@.bar").is_err());
        assert!(email("foo@bar..com").is_err());
        assert!(email("foo bar@example.com").is_err());
        assert!(email("foo@@example.com").is_err());
        assert!(email("foo@example.c").is_err());
        assert!(email("not-an-email").is_err());
    }

    #[test]
    fn one_of_works() {
        assert!(one_of("read", &["create", "read"]).is_ok());
        assert!(one_of("nope", &["create", "read"]).is_err());
    }

    #[test]
    fn integer_accepts_whole_numbers() {
        assert!(integer(0.0).is_ok());
        assert!(integer(3.0).is_ok());
        assert!(integer(-7.0).is_ok());
    }

    #[test]
    fn integer_rejects_fractions_and_non_finite() {
        assert!(integer(1.5).is_err());
        assert!(integer(-0.1).is_err());
        assert!(integer(f64::NAN).is_err());
        assert!(integer(f64::INFINITY).is_err());
    }

    #[test]
    fn min_max_bounds() {
        assert!(min(5.0, 5.0).is_ok());
        assert!(min(5.0, 6.0).is_err());
        assert!(max(5.0, 5.0).is_ok());
        assert!(max(5.0, 4.0).is_err());
    }

    #[test]
    fn pattern_accepts_a_match() {
        assert!(pattern("hello", "^h").is_ok());
        assert!(pattern("ab", "^[^<>]+$").is_ok());
    }

    #[test]
    fn pattern_rejects_a_miss() {
        let (code, _) = pattern("<script>", "^[^<>]+$").expect_err("angle brackets");
        assert_eq!(code, "pattern");
    }

    #[test]
    fn pattern_with_i_flag_is_case_insensitive() {
        assert!(pattern_with_flags("HTTPS://Example.com/a", r"^https?://\S+$", Some("i")).is_ok());
        assert!(pattern("HTTPS://Example.com/a", r"^https?://\S+$").is_err());
    }

    #[test]
    fn pattern_with_s_rejects_whitespace_in_url_shape() {
        assert!(
            pattern_with_flags("https://example.com/a b", r"^https?://\S+$", Some("i")).is_err()
        );
    }

    #[test]
    fn pattern_rejects_an_invalid_regex() {
        let (code, _) = pattern("x", "(").expect_err("unbalanced");
        assert_eq!(code, "invalid_rule");
    }
}
