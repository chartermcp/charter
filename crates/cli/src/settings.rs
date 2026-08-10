//! Settings read straight from the environment rather than through clap.
//!
//! These skip clap's `env = ...` fallback (see [`crate::flags`]) because a
//! connection URL carries credentials, which should never land in shell
//! history or `ps`.

/// `lookup` is taken explicitly rather than read from the environment
/// directly, so tests can drive it without mutating process globals.
fn required(
    key: &str,
    lookup: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> std::io::Result<String> {
    lookup(key).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{key} not set — put it in .env or the environment"),
        )
    })
}

/// The Postgres connection URL that every database-backed subcommand needs.
///
/// # Errors
///
/// Returns an error when `DATABASE_URL` is unset.
pub(crate) fn database_url() -> std::io::Result<String> {
    required("DATABASE_URL", |key| std::env::var(key))
}

/// Read an optional numeric setting from the environment.
///
/// An unset variable is `None`, but a malformed one is an error rather than
/// a silent fallback to the default. `lookup` is taken explicitly rather than
/// read from the environment directly, so tests can drive it without
/// mutating process globals.
///
/// # Errors
///
/// Returns [`std::io::ErrorKind::InvalidInput`] when the variable is set to
/// something that doesn't parse as `T`.
pub(crate) fn env_number<T: std::str::FromStr>(
    key: &str,
    lookup: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> std::io::Result<Option<T>> {
    let Ok(raw) = lookup(key) else {
        return Ok(None);
    };

    raw.trim().parse().map(Some).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{key}: expected a number, got `{raw}`"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Each test injects its own `lookup` closure instead of touching the
    // process environment, so nothing races with a sibling test in the same
    // binary; `database_url()` itself is untested for absence since it reads
    // a fixed key through the real `std::env::var`.

    fn absent(_: &str) -> Result<String, std::env::VarError> {
        Err(std::env::VarError::NotPresent)
    }

    #[test]
    fn a_missing_variable_is_reported_with_its_name() {
        let err = required("CHARTER_TEST_SETTINGS_ABSENT", absent).unwrap_err();

        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        assert!(
            err.to_string().contains("CHARTER_TEST_SETTINGS_ABSENT"),
            "{err}"
        );
        assert!(err.to_string().contains(".env"), "{err}");
    }

    #[test]
    fn a_present_variable_is_returned() {
        let value = required("CHARTER_TEST_SETTINGS_PRESENT", |_| {
            Ok("postgres://localhost/db".to_owned())
        })
        .unwrap();

        assert_eq!(value, "postgres://localhost/db");
    }

    #[test]
    fn an_unset_variable_is_none() {
        assert_eq!(
            env_number::<u32>("CHARTER_TEST_SERVE_UNSET", absent).unwrap(),
            None
        );
    }

    #[test]
    fn a_malformed_value_is_rejected() {
        let err =
            env_number::<u32>("CHARTER_TEST_SERVE_BAD", |_| Ok("twelve".to_owned())).unwrap_err();

        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("expected a number"), "{err}");
    }

    #[test]
    fn surrounding_whitespace_is_tolerated() {
        let value =
            env_number::<u32>("CHARTER_TEST_SERVE_PADDED", |_| Ok(" 32 ".to_owned())).unwrap();

        assert_eq!(value, Some(32));
    }
}
