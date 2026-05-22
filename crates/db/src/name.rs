use sha2::{Digest, Sha256};

const MAX_LEN: usize = 63;
const HASH_HEX_LEN: usize = 8;

/// Return a Postgres-safe identifier derived from `raw`.
///
/// - Characters outside `[a-z0-9_]` are lowercased or replaced with `_`.
/// - A leading digit is prefixed with `_`.
/// - Names longer than 63 bytes are truncated and suffixed with `_<8 hex>`
///   derived from the *original* input. The same input always yields the
///   same output.
pub fn safe_table_name(raw: &str) -> String {
    let mut normalized: String = raw
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '_' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => '_',
        })
        .collect();

    if normalized.is_empty() {
        normalized.push('_');
    }
    if normalized.as_bytes()[0].is_ascii_digit() {
        normalized.insert(0, '_');
    }

    if normalized.len() <= MAX_LEN {
        return normalized;
    }

    let prefix_len = MAX_LEN - HASH_HEX_LEN - 1;
    let digest = Sha256::digest(raw.as_bytes());
    let hash_hex = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    let prefix: String = normalized.chars().take(prefix_len).collect();
    format!("{prefix}_{hash_hex}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passthrough_short_names() {
        assert_eq!(safe_table_name("users"), "users");
        assert_eq!(safe_table_name("user_events"), "user_events");
    }

    #[test]
    fn lowercases_and_replaces_invalid_chars() {
        assert_eq!(safe_table_name("User-Events"), "user_events");
        assert_eq!(safe_table_name("Foo.Bar Baz"), "foo_bar_baz");
    }

    #[test]
    fn prefixes_leading_digit() {
        assert_eq!(safe_table_name("123abc"), "_123abc");
    }

    #[test]
    fn truncates_long_names_with_hash_suffix() {
        let long = "a".repeat(120);
        let out = safe_table_name(&long);
        assert_eq!(out.len(), MAX_LEN);
        assert!(out.starts_with("aaaa"));
        // underscore separates prefix from 8 hex digits
        let (_, suffix) = out.split_at(MAX_LEN - HASH_HEX_LEN - 1);
        assert!(suffix.starts_with('_'));
        assert_eq!(suffix.len(), HASH_HEX_LEN + 1);
    }

    #[test]
    fn truncation_is_deterministic() {
        let long = format!("very_long_name_{}", "x".repeat(80));
        assert_eq!(safe_table_name(&long), safe_table_name(&long));
    }

    #[test]
    fn distinct_long_names_get_distinct_hashes() {
        let a = format!("prefix_{}", "x".repeat(80));
        let b = format!("prefix_{}", "y".repeat(80));
        assert_ne!(safe_table_name(&a), safe_table_name(&b));
    }

    #[test]
    fn empty_input_yields_valid_identifier() {
        assert_eq!(safe_table_name(""), "_");
    }
}
