/// Validate a resource or field identifier against the Charter naming rules.
pub fn validate_identifier(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(String::from("Name cannot be empty"));
    }

    if name.len() > 100 {
        return Err(String::from("Name cannot exceed 100 characters"));
    }

    if name.starts_with('_') {
        return Err(String::from("Names starting with `_` are reserved for system tables"));
    }

    if name == "auth_users" {
        return Err(String::from("`auth_users` is a reserved resource name"));
    }

    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(String::from("Name cannot be empty"));
    };

    if !first.is_ascii_alphabetic() {
        return Err(String::from("Name must start with a letter"));
    }

    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(String::from(
            "Name can only contain letters, digits, and underscores",
        ));
    }

    Ok(())
}

/// Normalize a display-ish name into a valid identifier (underscores, lowercase ASCII).
pub fn normalize_identifier(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .split('_')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}
