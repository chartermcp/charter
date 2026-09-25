use sha2::{Digest, Sha256};

const MAX_LEN: usize = 63;
const HASH_HEX_LEN: usize = 8;

/// Return a Postgres-safe identifier derived from `raw` for a user-defined
/// resource table.
///
/// Characters outside `[a-z0-9_]` are lowercased or replaced with `_`, and
/// names over 63 bytes are truncated with a deterministic `_<8 hex>` suffix
/// derived from the original input. An empty name, or one starting with a
/// digit, gains a leading `_` so the result is always a legal identifier.
///
/// This is a sanitizer, not a namespace guard: keeping resource tables clear of
/// Charter's own is the job of the reserved `metadata_` prefix
/// (`validation::rules::not_reserved_prefix`).
pub fn safe_table_name(raw: &str) -> String {
    let normalized: String = raw
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '_' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => '_',
        })
        .collect();

    let candidate = match normalized.chars().next() {
        None => "_".to_owned(),
        Some(c) if c.is_ascii_digit() => format!("_{normalized}"),
        Some(_) => normalized,
    };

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
    fn passes_valid_identifiers_through_unchanged() {
        assert_eq!(safe_table_name("posts"), "posts");
        assert_eq!(safe_table_name("user_events"), "user_events");
    }

    #[test]
    fn lowercases_and_replaces_invalid_chars() {
        assert_eq!(safe_table_name("User-Events"), "user_events");
        assert_eq!(safe_table_name("Foo.Bar Baz"), "foo_bar_baz");
    }

    #[test]
    fn leading_digit_gets_an_underscore() {
        assert_eq!(safe_table_name("123abc"), "_123abc");
    }

    #[test]
    fn truncates_long_names_with_hash_suffix() {
        let long = "a".repeat(120);
        let out = safe_table_name(&long);
        assert_eq!(out.len(), MAX_LEN);
        assert!(out.starts_with("aaa"));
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

    #[test]
    fn a_leading_underscore_is_preserved_not_doubled() {
        assert_eq!(safe_table_name("_private"), "_private");
        assert_ne!(safe_table_name("_private"), safe_table_name("private"));
    }

    #[test]
    fn is_idempotent_on_reapplication() {
        for name in ["posts", "_private", "123abc", "", "User-Events"] {
            let once = safe_table_name(name);
            assert_eq!(safe_table_name(&once), once, "not idempotent for {name:?}");
        }
        let long = "a".repeat(120);
        let once = safe_table_name(&long);
        assert_eq!(safe_table_name(&once), once);
    }
}
