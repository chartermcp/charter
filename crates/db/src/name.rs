use sha2::{Digest, Sha256};

const MAX_LEN: usize = 63;
const HASH_HEX_LEN: usize = 8;

/// Return a Postgres-safe identifier derived from `raw` for a user-defined
/// resource table.
///
/// - The result is always prefixed with `_` so resource tables never collide
///   with system tables (`users`, `resources`, …).
/// - Characters outside `[a-z0-9_]` are lowercased or replaced with `_`.
/// - Names longer than 63 bytes are truncated and suffixed with `_<8 hex>`
///   derived from the *original* input. The same input always yields the
///   same output.
pub fn safe_table_name(raw: &str) -> String {
    let normalized: String = raw
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '_' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => '_',
        })
        .collect();

    let body = if normalized.is_empty() {
        String::new()
    } else {
        normalized
    };

    let candidate = format!("_{body}");

    if candidate.len() <= MAX_LEN {
        return candidate;
    }

    let prefix_len = MAX_LEN - HASH_HEX_LEN - 1;
    let digest = Sha256::digest(raw.as_bytes());
    let hash_hex = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    let prefix: String = candidate.chars().take(prefix_len).collect();
    format!("{prefix}_{hash_hex}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn always_prefixed_with_underscore() {
        assert_eq!(safe_table_name("posts"), "_posts");
        assert_eq!(safe_table_name("user_events"), "_user_events");
    }

    #[test]
    fn lowercases_and_replaces_invalid_chars() {
        assert_eq!(safe_table_name("User-Events"), "_user_events");
        assert_eq!(safe_table_name("Foo.Bar Baz"), "_foo_bar_baz");
    }

    #[test]
    fn leading_digit_is_safe_after_prefix() {
        assert_eq!(safe_table_name("123abc"), "_123abc");
    }

    #[test]
    fn truncates_long_names_with_hash_suffix() {
        let long = "a".repeat(120);
        let out = safe_table_name(&long);
        assert_eq!(out.len(), MAX_LEN);
        assert!(out.starts_with("_aaa"));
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
