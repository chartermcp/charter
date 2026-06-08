//! Reusable password character-class checks.
//!
//! Each returns `Ok(())` on success and `Err((code, message))` on failure,
//! matching the signature used by [`validation::rules`] so they slot directly
//! into [`validation::Validator::check`].

/// Require at least one uppercase letter (`A`-`Z` and Unicode uppercase).
pub fn has_uppercase(value: &str) -> Result<(), (&'static str, String)> {
    if value.chars().any(char::is_uppercase) {
        Ok(())
    } else {
        Err((
            "password_uppercase",
            "must contain an uppercase letter".to_owned(),
        ))
    }
}

/// Require at least one lowercase letter (`a`-`z` and Unicode lowercase).
pub fn has_lowercase(value: &str) -> Result<(), (&'static str, String)> {
    if value.chars().any(char::is_lowercase) {
        Ok(())
    } else {
        Err((
            "password_lowercase",
            "must contain a lowercase letter".to_owned(),
        ))
    }
}

/// Require at least one digit.
pub fn has_number(value: &str) -> Result<(), (&'static str, String)> {
    if value.chars().any(char::is_numeric) {
        Ok(())
    } else {
        Err(("password_number", "must contain a number".to_owned()))
    }
}

/// Require at least one special character — anything that is not a letter, a
/// digit, or whitespace (so ASCII punctuation `!@#$%…` and Unicode symbols all
/// count, but a literal space does not).
pub fn has_special(value: &str) -> Result<(), (&'static str, String)> {
    if value
        .chars()
        .any(|c| !c.is_alphanumeric() && !c.is_whitespace())
    {
        Ok(())
    } else {
        Err((
            "password_special",
            "must contain a special character".to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uppercase() {
        assert!(has_uppercase("Abc").is_ok());
        assert!(has_uppercase("abc").is_err());
    }

    #[test]
    fn lowercase() {
        assert!(has_lowercase("ABc").is_ok());
        assert!(has_lowercase("ABC").is_err());
    }

    #[test]
    fn number() {
        assert!(has_number("ab1").is_ok());
        assert!(has_number("abc").is_err());
    }

    #[test]
    fn special() {
        assert!(has_special("ab!").is_ok());
        assert!(has_special("ab#c").is_ok());
        assert!(has_special("abc1").is_err());
        // A space is whitespace, not a special character.
        assert!(has_special("ab c").is_err());
    }
}
