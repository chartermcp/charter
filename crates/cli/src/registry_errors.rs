//! Renders a [`registry::RegistryError`] as a CLI-facing [`std::io::Error`],
//! shared by every command group that talks to a `registry::*` type
//! directly (`charter resources`, and soon `charter fields`).
//!
//! Flattening `RegistryError` through `std::io::Error::other` would collapse
//! validation failures and constraint violations into a useless one-liner;
//! this module unpacks each variant so the operator sees which field or
//! constraint actually failed.

use registry::RegistryError;
use validation::ValidationErrors;

/// A unique-constraint message callback: `(constraint, extracted value)` in,
/// a message out, or `None` to decline and fall back to the generic
/// message. Named only to keep clippy's `type_complexity` quiet; the
/// underlying type is unchanged, so callers pass a plain closure reference.
type UniqueMessage<'a> = &'a dyn Fn(&str, Option<&str>) -> Option<String>;

/// Render a [`RegistryError`] as a CLI-facing error.
///
/// `noun` names the kind of record in the message (`"resource"`,
/// `"field"`, ...). `unique`, when given, gets first refusal on a
/// [`db::Error::UniqueViolation`]'s `(constraint, extracted value)`; if it
/// returns `None` — or there's no `unique`, or the violation names no
/// constraint — the generic constraint-shaped message is used instead.
pub(crate) fn render_registry_error(
    err: RegistryError,
    noun: &str,
    unique: Option<UniqueMessage<'_>>,
) -> std::io::Error {
    // No `_` fallback: a new `RegistryError` variant must fail to compile
    // here rather than silently falling through to a generic message.
    match err {
        RegistryError::NotFound => std::io::Error::other(format!("{noun} not found")),
        RegistryError::Validation(errors) => {
            std::io::Error::other(render_validation_errors(&errors, noun))
        }
        RegistryError::Database(db_err) => std::io::Error::other(render_db_error(db_err, unique)),
        RegistryError::Json(json_err) => std::io::Error::other(format!("invalid JSON: {json_err}")),
    }
}

/// `main.rs` already prefixes stderr with `error: `
/// (`crates/cli/src/output.rs:77-79`), so this starts with the message body
/// rather than another `error:` — otherwise the printed line would read
/// `error: error: invalid resource`.
fn render_validation_errors(errors: &ValidationErrors, noun: &str) -> String {
    let lines = errors.errors.iter().map(|field_error| {
        format!(
            "  {}: {} ({})",
            field_error.field, field_error.message, field_error.code
        )
    });
    std::iter::once(format!("invalid {noun}"))
        .chain(lines)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Render a [`db::Error`] as plain-language text, with no leading `error:`.
fn render_db_error(err: db::Error, unique: Option<UniqueMessage<'_>>) -> String {
    // No `_` fallback, same reasoning as `render_registry_error`.
    match err {
        db::Error::UniqueViolation { constraint, detail } => {
            unique_violation_message(constraint.as_deref(), detail.as_deref(), unique)
        }
        db::Error::ForeignKeyViolation { constraint, detail } => {
            let value = detail.as_deref().and_then(extract_key_value);
            constraint.as_deref().map_or_else(
                || "references a row that does not exist".to_owned(),
                |constraint| {
                    value.map_or_else(
                        || format!("references a row that does not exist (constraint `{constraint}`)"),
                        |value| format!(
                            "references `{value}` which does not exist (constraint `{constraint}`)"
                        ),
                    )
                },
            )
        }
        db::Error::NotNullViolation { column } => column.map_or_else(
            || "a required field cannot be empty".to_owned(),
            |column| format!("`{column}` is required and cannot be empty"),
        ),
        db::Error::CheckViolation { constraint } => constraint.map_or_else(
            || "violates a check constraint".to_owned(),
            |constraint| format!("violates check constraint `{constraint}`"),
        ),
        db::Error::InvalidJsonKey(key) => format!("invalid jsonb key or path: {key}"),
        db::Error::ReservedTableName(name) => {
            format!("`{name}` is reserved for Charter's own tables")
        }
        db::Error::Sqlx(err) => err.to_string(),
        db::Error::Internal(message) => message,
    }
}

/// Plain-language message for a unique-constraint violation.
///
/// `unique` gets first refusal at naming a specific constraint (e.g.
/// `resources_name_key`, synthesized by `registry::Resources::create`'s
/// pre-flight name-conflict check,
/// `crates/registry/src/resources.rs:50-55`, so that pre-flight rejection
/// and a real Postgres race read identically). Any constraint it declines,
/// or there is no `unique`, falls back to a generic-but-informative message.
fn unique_violation_message(
    constraint: Option<&str>,
    detail: Option<&str>,
    unique: Option<UniqueMessage<'_>>,
) -> String {
    let value = detail.and_then(extract_key_value);
    match constraint {
        Some(name) => {
            if let Some(message) = unique.and_then(|f| f(name, value.as_deref())) {
                return message;
            }
            value.map_or_else(
                || format!("a duplicate value violates constraint `{name}`"),
                |value| format!("a record with `{value}` already exists (constraint `{name}`)"),
            )
        }
        None => "a duplicate value already exists".to_owned(),
    }
}

/// Pulls the value out of Postgres' `Key (name)=(posts) already exists.`
/// detail string, e.g. `posts`. Reimplements `parse_key_detail` from
/// `crates/server/src/handlers/metadata/error.rs`, which is crate-private
/// to `server`.
pub(crate) fn extract_key_value(detail: &str) -> Option<String> {
    let after_key = detail.trim_start().strip_prefix("Key (")?;
    let (_, rest) = after_key.split_once(")=(")?;
    // `) ` is the actual Postgres terminator; `rfind(')')` would over-eat if
    // a value itself contains `)`.
    let end = rest.find(") ")?;
    #[expect(
        clippy::string_slice,
        reason = "`end` is a byte offset from str::find, not an arbitrary index"
    )]
    let value = &rest[..end];
    Some(value.to_owned())
}

#[cfg(test)]
mod tests {
    use validation::FieldError;

    use super::*;

    fn field_error(field: &str, code: &'static str, message: &str) -> FieldError {
        FieldError {
            field: field.to_owned(),
            code,
            message: message.to_owned(),
        }
    }

    #[test]
    fn render_validation_errors_renders_one_line_per_field_error() {
        let errors = ValidationErrors {
            errors: vec![
                field_error(
                    "name",
                    "invalid_identifier",
                    "contains invalid character `d`",
                ),
                field_error(
                    "description",
                    "max_length",
                    "must be at most 4096 characters",
                ),
            ],
        };

        let rendered = render_validation_errors(&errors, "resource");

        assert_eq!(
            rendered,
            "invalid resource\n  name: contains invalid character `d` (invalid_identifier)\n  description: must be at most 4096 characters (max_length)"
        );
    }

    #[test]
    fn render_validation_errors_with_no_field_errors_still_labels_the_failure() {
        let errors = ValidationErrors { errors: vec![] };

        assert_eq!(
            render_validation_errors(&errors, "resource"),
            "invalid resource"
        );
    }

    #[test]
    fn extract_key_value_parses_a_real_postgres_detail_string() {
        let value = extract_key_value("Key (name)=(posts) already exists.");

        assert_eq!(value.as_deref(), Some("posts"));
    }

    #[test]
    fn extract_key_value_parses_a_compound_key_as_one_joined_string() {
        let value = extract_key_value("Key (resource_id, name)=(8c3e2f1a, title) already exists.");

        assert_eq!(value.as_deref(), Some("8c3e2f1a, title"));
    }

    #[test]
    fn extract_key_value_returns_none_for_malformed_detail_without_panicking() {
        assert_eq!(extract_key_value("something unrelated"), None);
        assert_eq!(extract_key_value("Key (name)=(posts"), None);
        assert_eq!(extract_key_value("Key (name"), None);
        assert_eq!(extract_key_value(""), None);
    }

    #[test]
    fn unique_violation_message_is_generic_for_a_different_constraint() {
        let message = unique_violation_message(
            Some("metadata_fields_resource_id_name_key"),
            Some("Key (resource_id, name)=(8c3e2f1a, title) already exists."),
            None,
        );

        assert_eq!(
            message,
            "a record with `8c3e2f1a, title` already exists (constraint `metadata_fields_resource_id_name_key`)"
        );
    }

    #[test]
    fn render_db_error_foreign_key_violation() {
        let err = db::Error::ForeignKeyViolation {
            constraint: Some("metadata_fields_resource_id_fkey".to_owned()),
            detail: Some(
                "Key (resource_id)=(8c3e2f1a-0000-0000-0000-000000000000) is not present in table \"resources\"."
                    .to_owned(),
            ),
        };

        assert_eq!(
            render_db_error(err, None),
            "references `8c3e2f1a-0000-0000-0000-000000000000` which does not exist (constraint `metadata_fields_resource_id_fkey`)"
        );
    }

    #[test]
    fn render_db_error_not_null_violation() {
        let err = db::Error::NotNullViolation {
            column: Some("name".to_owned()),
        };

        assert_eq!(
            render_db_error(err, None),
            "`name` is required and cannot be empty"
        );
    }

    #[test]
    fn render_db_error_check_violation() {
        let err = db::Error::CheckViolation {
            constraint: Some("metadata_resources_name_check".to_owned()),
        };

        assert_eq!(
            render_db_error(err, None),
            "violates check constraint `metadata_resources_name_check`"
        );
    }

    #[test]
    fn render_db_error_invalid_json_key() {
        let err = db::Error::InvalidJsonKey("bad.key".to_owned());

        assert_eq!(
            render_db_error(err, None),
            "invalid jsonb key or path: bad.key"
        );
    }

    #[test]
    fn render_db_error_internal_relays_the_message_verbatim() {
        let err = db::Error::Internal("something went wrong internally".to_owned());

        assert_eq!(
            render_db_error(err, None),
            "something went wrong internally"
        );
    }

    #[tokio::test]
    async fn render_db_error_sqlx_relays_the_underlying_message() {
        // A malformed connection URL fails at parse time, before any socket
        // I/O, so this reliably produces a real `db::Error::Sqlx` without a
        // database.
        let result = db::connect(&db::ConnectOptions::new("not-postgres://nope")).await;
        let db::Error::Sqlx(sqlx_err) = result.expect_err("malformed url must fail to connect")
        else {
            panic!("expected a Sqlx-classified error for a malformed connection url");
        };
        let expected = sqlx_err.to_string();

        assert_eq!(render_db_error(db::Error::Sqlx(sqlx_err), None), expected);
    }

    #[test]
    fn render_registry_error_not_found() {
        let rendered = render_registry_error(RegistryError::NotFound, "resource", None).to_string();

        assert_eq!(rendered, "resource not found");
    }

    #[test]
    fn render_registry_error_validation() {
        let errors = ValidationErrors {
            errors: vec![field_error("name", "required", "must not be empty")],
        };

        let rendered =
            render_registry_error(RegistryError::Validation(errors), "resource", None).to_string();

        assert_eq!(
            rendered,
            "invalid resource\n  name: must not be empty (required)"
        );
    }

    #[test]
    fn render_registry_error_json() {
        let json_err = serde_json::from_str::<serde_json::Value>("not json")
            .expect_err("malformed input must fail to parse");
        let expected = format!("invalid JSON: {json_err}");

        let rendered =
            render_registry_error(RegistryError::Json(json_err), "resource", None).to_string();

        assert_eq!(rendered, expected);
    }

    #[test]
    fn render_registry_error_not_found_uses_the_given_noun() {
        let rendered = render_registry_error(RegistryError::NotFound, "field", None).to_string();

        assert_eq!(rendered, "field not found");
    }
}
