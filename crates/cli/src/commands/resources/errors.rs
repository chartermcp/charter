//! `charter resources`-specific wiring over [`crate::registry_errors`]: just
//! the "resource" noun and the `resources_name_key` unique-constraint
//! message.

use registry::RegistryError;

/// Render a [`RegistryError`] as a CLI-facing error for `charter resources`.
pub(super) fn render_registry_error(err: RegistryError) -> crate::CliError {
    crate::registry_errors::render_registry_error(err, "resource", Some(&resource_unique_message))
}

/// `resources_name_key` gets a name-shaped message because
/// `registry::Resources::create` synthesizes this exact constraint/detail
/// shape for its pre-flight name-conflict check
/// (`crates/registry/src/resources.rs:50-55`), so that pre-flight rejection
/// and a real Postgres race read identically. Any other constraint declines,
/// falling back to `registry_errors`'s generic message.
fn resource_unique_message(constraint: &str, value: Option<&str>) -> Option<String> {
    if constraint != "metadata_resources_name_key" {
        return None;
    }
    Some(value.map_or_else(
        || "a resource with that name already exists".to_owned(),
        |name| format!("a resource named `{name}` already exists"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // `unique_violation_message` no longer exists locally now that the
    // generic match lives in `registry_errors`, so this drives the same
    // scenario through the public entry point instead.
    #[test]
    fn unique_violation_message_names_the_resource_for_resources_name_key() {
        let err = db::Error::UniqueViolation {
            constraint: Some("metadata_resources_name_key".to_owned()),
            detail: Some("Key (name)=(posts) already exists.".to_owned()),
        };

        let rendered = render_registry_error(RegistryError::Database(err)).to_string();

        assert_eq!(rendered, "a resource named `posts` already exists");
    }

    #[test]
    fn render_db_error_unique_violation() {
        let err = db::Error::UniqueViolation {
            constraint: Some("metadata_resources_name_key".to_owned()),
            detail: Some("Key (name)=(posts) already exists.".to_owned()),
        };

        assert_eq!(
            render_registry_error(RegistryError::Database(err)).to_string(),
            "a resource named `posts` already exists"
        );
    }

    #[test]
    fn render_registry_error_database() {
        let err = db::Error::UniqueViolation {
            constraint: Some("metadata_resources_name_key".to_owned()),
            detail: Some("Key (name)=(posts) already exists.".to_owned()),
        };

        let rendered = render_registry_error(RegistryError::Database(err)).to_string();

        assert_eq!(rendered, "a resource named `posts` already exists");
    }
}
