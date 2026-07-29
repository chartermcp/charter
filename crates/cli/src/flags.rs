//! Value parsers shared by the CLI's clap definitions.
//!
//! clap accepts any `Fn(&str) -> Result<T, E>` as a `value_parser`, so these are
//! plain functions rather than `TypedValueParser` implementations.

/// Parse a boolean flag the way the rest of the codebase reads truthiness.
///
/// The value is trimmed and lowercased, then matched against the same spellings
/// the `disabled_from_env()` helpers use — `crates/docs/src/lib.rs`,
/// `crates/mcp_server/src/lib.rs`, `crates/server/src/handlers/openapi.rs` and
/// `crates/server/src/handlers/metadata/mod.rs` all apply the identical
/// trim + ASCII-lowercase + `1`/`true`/`on`/`yes` rule. Routing clap through
/// this parser keeps a single truthiness convention across the project, so a
/// value that switches a feature off in one place switches it off everywhere.
///
/// This parser exists because clap runs values sourced from `env = ...` through
/// the argument's value parser, and the default parser for a `bool` field is
/// `BoolValueParser`, which only accepts the byte-exact strings `"true"` and
/// `"false"`. Without this, `CHARTER_DISABLE_DOCS=1` would abort the process
/// during argument parsing instead of doing the obvious thing.
///
/// # Accepted values
///
/// - true: `1`, `true`, `on`, `yes`
/// - false: empty, `0`, `false`, `off`, `no`
///
/// The empty string maps to `false` on purpose: `.env` files routinely carry
/// bare `KEY=` lines, and a user who writes one means "leave this alone" rather
/// than "fail to start".
///
/// # Errors
///
/// Returns an error naming the offending value and listing the accepted
/// spellings when the value is not recognised. Failing loudly is deliberate —
/// a typo such as `CHARTER_DISABLE_DOCS=flase` should not silently unmount the
/// docs site by being read as "not truthy".
pub(crate) fn truthy(value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Ok(true),
        "" | "0" | "false" | "off" | "no" => Ok(false),
        _ => Err(format!(
            "expected one of 1/true/on/yes or 0/false/off/no, got `{value}`"
        )),
    }
}

/// Parse a small unsigned level, such as a repeatable verbosity count supplied
/// as a single number.
///
/// The value is trimmed before parsing. An empty value yields `0` for the same
/// reason [`truthy`] treats it as `false`: a bare `KEY=` line in a `.env` file
/// means "unset", and the natural reading of an unset level is the lowest one.
///
/// # Errors
///
/// Returns an error naming the offending value and the valid range when the
/// value is not an integer in `0..=255`.
pub(crate) fn level(value: &str) -> Result<u8, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    trimmed
        .parse::<u8>()
        .map_err(|_| format!("expected a number in 0-255, got `{value}`"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    #[test]
    fn true_spellings_are_accepted() {
        for value in ["1", "true", "on", "yes"] {
            assert_eq!(truthy(value), Ok(true), "{value}");
        }
    }

    #[test]
    fn false_spellings_are_accepted() {
        for value in ["", "0", "false", "off", "no"] {
            assert_eq!(truthy(value), Ok(false), "{value}");
        }
    }

    #[test]
    fn truthy_ignores_case() {
        assert_eq!(truthy("ON"), Ok(true));
        assert_eq!(truthy("TruE"), Ok(true));
        assert_eq!(truthy("No"), Ok(false));
        assert_eq!(truthy("OFF"), Ok(false));
    }

    #[test]
    fn truthy_ignores_surrounding_whitespace() {
        assert_eq!(truthy(" yes "), Ok(true));
        assert_eq!(truthy("\tno\n"), Ok(false));
        assert_eq!(truthy("   "), Ok(false));
    }

    #[test]
    fn empty_is_false() {
        assert_eq!(truthy(""), Ok(false));
    }

    #[test]
    fn unrecognised_value_is_an_error() {
        let err = truthy("flase").unwrap_err();

        assert!(err.contains("flase"), "{err}");
        assert!(err.contains("1/true/on/yes"), "{err}");
        assert!(err.contains("0/false/off/no"), "{err}");
    }

    #[test]
    fn truthy_error_shows_the_untrimmed_value() {
        let err = truthy(" Maybe ").unwrap_err();

        assert!(err.contains("` Maybe `"), "{err}");
    }

    #[test]
    fn level_accepts_the_full_range() {
        assert_eq!(level(""), Ok(0));
        assert_eq!(level("0"), Ok(0));
        assert_eq!(level("3"), Ok(3));
        assert_eq!(level("255"), Ok(255));
        assert_eq!(level(" 2 "), Ok(2));
    }

    #[test]
    fn level_rejects_out_of_range_and_non_numbers() {
        let overflow = level("256").unwrap_err();
        assert!(overflow.contains("256"), "{overflow}");
        assert!(overflow.contains("0-255"), "{overflow}");

        let nonsense = level("abc").unwrap_err();
        assert!(nonsense.contains("abc"), "{nonsense}");
    }
}
