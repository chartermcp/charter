//! Settings read straight from the environment rather than through clap.
//!
//! Most of the CLI's settings ride clap's `env = ...` fallback (see
//! [`crate::flags`] for the value parsers that makes necessary). The ones here
//! deliberately do not: a connection URL carries credentials, and an env-only
//! setting never lands in shell history or `ps`. The sizing knobs follow it so
//! deployment config lives in one place. See the note in [`crate::commands`]'
//! `serve`.
//!
//! Not to be confused with the `.env` *file* loader in the binary crate's
//! `env` module, which populates the environment this module then reads.

/// Read a required setting, or fail naming the variable that was missing.
///
/// # Errors
///
/// Returns [`std::io::ErrorKind::NotFound`] when the variable is unset or not
/// valid Unicode, with a message naming `key` and pointing at the two places a
/// user can set it.
fn required(key: &str) -> std::io::Result<String> {
    std::env::var(key).map_err(|_| {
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
/// Returns an error when `DATABASE_URL` is unset — see [`required`].
pub(crate) fn database_url() -> std::io::Result<String> {
    required("DATABASE_URL")
}

/// Read an optional numeric setting from the environment.
///
/// An unset variable is `None`, but a value that doesn't parse is an error
/// rather than a silent fallback: clap used to reject a malformed
/// `DATABASE_MAX_CONNECTIONS` outright, and quietly serving with the default
/// pool size instead would be a worse trade.
///
/// # Errors
///
/// Returns [`std::io::ErrorKind::InvalidInput`] when the variable is set to
/// something that doesn't parse as `T`.
pub(crate) fn env_number<T: std::str::FromStr>(key: &str) -> std::io::Result<Option<T>> {
    let Ok(raw) = std::env::var(key) else {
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
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    // These tests each use a key unique to the test rather than a shared one,
    // so nothing here races with a sibling test in the same binary. That rules
    // out testing `database_url()` for absence directly — it reads a fixed key
    // that the surrounding environment may well have set — which is why the
    // fallible half lives in `required` and is tested through that.

    #[test]
    fn a_missing_variable_is_reported_with_its_name() {
        let err = required("CHARTER_TEST_SETTINGS_ABSENT").unwrap_err();

        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        assert!(
            err.to_string().contains("CHARTER_TEST_SETTINGS_ABSENT"),
            "{err}"
        );
        assert!(err.to_string().contains(".env"), "{err}");
    }

    #[test]
    fn a_present_variable_is_returned() {
        // SAFETY: this key is unique to this test, so no other thread reads it.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("CHARTER_TEST_SETTINGS_PRESENT", "postgres://localhost/db");
        };

        assert_eq!(
            required("CHARTER_TEST_SETTINGS_PRESENT").unwrap(),
            "postgres://localhost/db"
        );
    }

    #[test]
    fn an_unset_variable_is_none() {
        assert_eq!(env_number::<u32>("CHARTER_TEST_SERVE_UNSET").unwrap(), None);
    }

    #[test]
    fn a_malformed_value_is_rejected() {
        // SAFETY: this key is unique to this test, so no other thread reads it.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("CHARTER_TEST_SERVE_BAD", "twelve");
        };

        let err = env_number::<u32>("CHARTER_TEST_SERVE_BAD").unwrap_err();

        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("expected a number"), "{err}");
    }

    #[test]
    fn surrounding_whitespace_is_tolerated() {
        // SAFETY: this key is unique to this test, so no other thread reads it.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("CHARTER_TEST_SERVE_PADDED", " 32 ");
        };

        assert_eq!(
            env_number::<u32>("CHARTER_TEST_SERVE_PADDED").unwrap(),
            Some(32)
        );
    }
}
