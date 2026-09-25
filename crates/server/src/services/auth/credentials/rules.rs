//! Reusable password character-class checks.
//!
//! Each returns `Ok(())` on success and `Err((code, message))` on failure,
//! matching the signature used by [`kernel::validation::rules`] so they slot directly
//! into [`kernel::validation::Validator::check`].

/// Require at least one uppercase letter (`A`-`Z` and Unicode uppercase).
pub(crate) fn has_uppercase(value: &str) -> Result<(), (&'static str, String)> {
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
pub(crate) fn has_lowercase(value: &str) -> Result<(), (&'static str, String)> {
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
pub(crate) fn has_number(value: &str) -> Result<(), (&'static str, String)> {
    if value.chars().any(char::is_numeric) {
        Ok(())
    } else {
        Err(("password_number", "must contain a number".to_owned()))
    }
}

/// Require at least one special character: not a letter, digit, or
/// whitespace.
pub(crate) fn has_special(value: &str) -> Result<(), (&'static str, String)> {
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
    fn has_uppercase_accepts_a_string_containing_an_uppercase_letter() {
        assert!(has_uppercase("Abc").is_ok());
    }

    #[test]
    fn has_uppercase_rejects_a_string_with_no_uppercase_letter() {
        assert!(has_uppercase("abc").is_err());
    }

    #[test]
    fn has_lowercase_accepts_a_string_containing_a_lowercase_letter() {
        assert!(has_lowercase("ABc").is_ok());
    }

    #[test]
    fn has_lowercase_rejects_a_string_with_no_lowercase_letter() {
        assert!(has_lowercase("ABC").is_err());
    }

    #[test]
    fn has_number_accepts_a_string_containing_a_digit() {
        assert!(has_number("ab1").is_ok());
    }

    #[test]
    fn has_number_rejects_a_string_with_no_digit() {
        assert!(has_number("abc").is_err());
    }

    #[test]
    fn has_special_accepts_a_string_containing_a_special_character() {
        assert!(has_special("ab!").is_ok());
        assert!(has_special("ab#c").is_ok());
    }

    #[test]
    fn has_special_rejects_a_string_with_no_special_character() {
        assert!(has_special("abc1").is_err());
        // A space is whitespace, not a special character.
        assert!(has_special("ab c").is_err());
    }
}
