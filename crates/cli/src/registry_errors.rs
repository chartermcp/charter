//! Renders a [`kernel::registry::RegistryError`] as a [`crate::CliError`], shared by
//! every command group that talks to a `kernel::registry::*` type directly.
//!
//! Each variant is unpacked rather than flattened to a string, so a validation
//! failure keeps one entry per field and a constraint violation keeps its own
//! error code — both of which the `--json` output then carries verbatim.

use kernel::registry::RegistryError;
use kernel::validation::ValidationErrors;

use crate::error::{CliError, Code};

/// A unique-constraint message callback: `(constraint, extracted value)` in,
/// a message out, or `None` to decline and fall back to the generic
/// message. Named only to keep clippy's `type_complexity` quiet; the
/// underlying type is unchanged, so callers pass a plain closure reference.
type UniqueMessage<'a> = &'a dyn Fn(&str, Option<&str>) -> Option<String>;

/// Render a [`RegistryError`] as a CLI-facing error.
///
/// `noun` names the kind of record in the message (`"resource"`,
/// `"field"`, ...). `unique`, when given, gets first refusal on a
/// [`kernel::db::Error::UniqueViolation`]'s `(constraint, extracted value)`; if it
/// returns `None` — or there's no `unique`, or the violation names no
/// constraint — the generic constraint-shaped message is used instead.
pub(crate) fn render_registry_error(
    err: RegistryError,
    noun: &str,
    unique: Option<UniqueMessage<'_>>,
) -> CliError {
    // No `_` fallback: a new `RegistryError` variant must fail to compile
    // here rather than silently falling through to a generic message.
    match err {
        RegistryError::NotFound => {
            CliError::new(Code::RegistryNotFound, format!("{noun} not found"))
                .with_step(format!("Run `charter {noun}s ls` to see what exists."))
        }
        RegistryError::Bound { count } => CliError::new(
            Code::RegistryBound,
            format!("{noun} is bound to {count} resource(s)"),
        )
        .with_step("Detach it first: charter resources detach <resource> <field>"),
        RegistryError::Validation(errors) => render_validation_errors(errors, noun),
        RegistryError::Database(db_err) => render_database_error(db_err, unique),
        RegistryError::Json(json_err) => CliError::new(
            Code::RuntimeSerializationFailed,
            format!("invalid JSON: {json_err}"),
        ),
    }
}

/// One [`CliError`] carrying every field that failed, so the human block and
/// the `--json` `fields` array come from the same data.
fn render_validation_errors(errors: ValidationErrors, noun: &str) -> CliError {
    CliError::new(Code::RegistryInvalid, format!("invalid {noun}")).with_fields(errors.errors)
}

/// Render a [`kernel::db::Error`] the same way [`render_registry_error`] does for
/// its database variant.
///
/// `unique`, when given, gets first refusal on a unique-constraint name.
pub(crate) fn render_database_error(
    err: kernel::db::Error,
    unique: Option<UniqueMessage<'_>>,
) -> CliError {
    // No `_` fallback, same reasoning as `render_registry_error`.
    match err {
        kernel::db::Error::UniqueViolation { constraint, detail } => CliError::new(
            Code::DbConflict,
            unique_violation_message(constraint.as_deref(), detail.as_deref(), unique),
        ),
        kernel::db::Error::ForeignKeyViolation { constraint, detail } => {
            let value = detail.as_deref().and_then(extract_key_value);
            let message = constraint.as_deref().map_or_else(
                || "references a row that does not exist".to_owned(),
                |constraint| {
                    value.map_or_else(
                        || format!("references a row that does not exist (constraint `{constraint}`)"),
                        |value| format!(
                            "references `{value}` which does not exist (constraint `{constraint}`)"
                        ),
                    )
                },
            );
            CliError::new(Code::DbForeignKeyViolation, message)
                .with_step("Create the referenced record first, then re-run.")
        }
        kernel::db::Error::NotNullViolation { column } => CliError::new(
            Code::DbMissingField,
            column.map_or_else(
                || "a required field cannot be empty".to_owned(),
                |column| format!("`{column}` is required and cannot be empty"),
            ),
        ),
        kernel::db::Error::CheckViolation { constraint } => CliError::new(
            Code::DbCheckViolation,
            constraint.map_or_else(
                || "violates a check constraint".to_owned(),
                |constraint| format!("violates check constraint `{constraint}`"),
            ),
        ),
        kernel::db::Error::InvalidJsonKey(key) => CliError::new(
            Code::DbInvalidJsonKey,
            format!("invalid jsonb key or path: {key}"),
        ),
        kernel::db::Error::ReservedTableName(name) => CliError::new(
            Code::DbReservedPrefix,
            format!("`{name}` is reserved for Charter's own tables"),
        )
        .with_step("Choose a name that does not start with Charter's reserved prefix."),
        kernel::db::Error::Sqlx(err) => CliError::new(Code::DbQueryFailed, err.to_string()),
        kernel::db::Error::Internal(message) => CliError::new(Code::DbQueryFailed, message),
        kernel::db::Error::UnsupportedScheme(scheme) => CliError::new(
            Code::ConfigInvalidEnv,
            format!("unsupported DATABASE_URL scheme `{scheme}`"),
        )
        .with_step("Use a postgres://, postgresql://, or sqlite: URL."),
    }
}

/// Plain-language message for a unique-constraint violation.
///
/// `unique` gets first refusal at naming a specific constraint (e.g.
/// `resources_name_key`, synthesized by `kernel::registry::Resources::create`'s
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

/// Every `kernel::db::Error` becomes a `CliError` with its own code; the generic
/// constraint messages apply when no command-specific `unique` callback does.
impl From<kernel::db::Error> for CliError {
    fn from(err: kernel::db::Error) -> Self {
        render_database_error(err, None)
    }
}

/// The `Database` port's error, routed through `db`'s own lossless conversion
/// so both spellings of a constraint violation get the same code.
impl From<kernel::db::DatabaseError> for CliError {
    fn from(err: kernel::db::DatabaseError) -> Self {
        Self::from(kernel::db::Error::from(err))
    }
}

#[cfg(test)]
mod tests {
    use kernel::validation::FieldError;

    use super::*;

    fn field_error(field: &str, code: &'static str, message: &str) -> FieldError {
        FieldError {
            field: field.to_owned(),
            code,
            message: message.to_owned(),
        }
    }

    #[test]
    fn validation_errors_are_kept_per_field_rather_than_flattened() {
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

        let rendered = render_validation_errors(errors, "resource");

        assert_eq!(rendered.code(), Code::RegistryInvalid);
        assert_eq!(rendered.summary(), "invalid resource");
        let fields = rendered.fields();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].field, "name");
        assert_eq!(fields[0].code, "invalid_identifier");
        assert_eq!(fields[0].message, "contains invalid character `d`");
        assert_eq!(fields[1].field, "description");
        assert_eq!(fields[1].code, "max_length");
    }

    #[test]
    fn a_validation_failure_with_no_field_errors_still_labels_the_failure() {
        let errors = ValidationErrors { errors: vec![] };

        let rendered = render_validation_errors(errors, "resource");

        assert_eq!(rendered.summary(), "invalid resource");
        assert!(rendered.fields().is_empty());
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
    fn render_database_error_foreign_key_violation() {
        let err = kernel::db::Error::ForeignKeyViolation {
            constraint: Some("metadata_fields_resource_id_fkey".to_owned()),
            detail: Some(
                "Key (resource_id)=(8c3e2f1a-0000-0000-0000-000000000000) is not present in table \"resources\"."
                    .to_owned(),
            ),
        };

        let rendered = render_database_error(err, None);

        assert_eq!(rendered.code(), Code::DbForeignKeyViolation);
        assert_eq!(
            rendered.summary(),
            "references `8c3e2f1a-0000-0000-0000-000000000000` which does not exist (constraint `metadata_fields_resource_id_fkey`)"
        );
    }

    #[test]
    fn render_database_error_not_null_violation() {
        let err = kernel::db::Error::NotNullViolation {
            column: Some("name".to_owned()),
        };

        let rendered = render_database_error(err, None);

        assert_eq!(rendered.code(), Code::DbMissingField);
        assert_eq!(rendered.summary(), "`name` is required and cannot be empty");
    }

    #[test]
    fn render_database_error_check_violation() {
        let err = kernel::db::Error::CheckViolation {
            constraint: Some("metadata_resources_name_check".to_owned()),
        };

        let rendered = render_database_error(err, None);

        assert_eq!(rendered.code(), Code::DbCheckViolation);
        assert_eq!(
            rendered.summary(),
            "violates check constraint `metadata_resources_name_check`"
        );
    }

    #[test]
    fn render_database_error_invalid_json_key() {
        let err = kernel::db::Error::InvalidJsonKey("bad.key".to_owned());

        let rendered = render_database_error(err, None);

        assert_eq!(rendered.code(), Code::DbInvalidJsonKey);
        assert_eq!(rendered.summary(), "invalid jsonb key or path: bad.key");
    }

    #[test]
    fn render_database_error_internal_relays_the_message_verbatim() {
        let err = kernel::db::Error::Internal("something went wrong internally".to_owned());

        let rendered = render_database_error(err, None);

        assert_eq!(rendered.code(), Code::DbQueryFailed);
        assert_eq!(rendered.summary(), "something went wrong internally");
    }

    #[test]
    fn render_database_error_reserved_table_name_names_the_way_out() {
        let err = kernel::db::Error::ReservedTableName("charter_x".to_owned());

        let rendered = render_database_error(err, None);

        assert_eq!(rendered.code(), Code::DbReservedPrefix);
        assert_eq!(rendered.next_steps().len(), 1);
    }

    #[tokio::test]
    async fn render_database_error_sqlx_relays_the_underlying_message() {
        // An unsupported scheme fails before any socket I/O.
        let result =
            kernel::db::connect(&kernel::db::ConnectOptions::new("not-postgres://nope")).await;
        let kernel::db::Error::UnsupportedScheme(scheme) =
            result.expect_err("unsupported scheme must fail to connect")
        else {
            panic!("expected UnsupportedScheme for a non-postgres/sqlite url");
        };
        assert_eq!(scheme, "not-postgres");

        let rendered = render_database_error(kernel::db::Error::UnsupportedScheme(scheme), None);

        assert_eq!(rendered.code(), Code::ConfigInvalidEnv);
        assert!(rendered.summary().contains("not-postgres"), "{rendered}");
    }

    #[test]
    fn render_registry_error_not_found() {
        let rendered = render_registry_error(RegistryError::NotFound, "resource", None);

        assert_eq!(rendered.code(), Code::RegistryNotFound);
        assert_eq!(rendered.summary(), "resource not found");
        assert_eq!(
            rendered.next_steps(),
            ["Run `charter resources ls` to see what exists."]
        );
    }

    #[test]
    fn render_registry_error_validation() {
        let errors = ValidationErrors {
            errors: vec![field_error("name", "required", "must not be empty")],
        };

        let rendered = render_registry_error(RegistryError::Validation(errors), "resource", None);

        assert_eq!(rendered.code(), Code::RegistryInvalid);
        assert_eq!(rendered.summary(), "invalid resource");
        assert_eq!(rendered.fields()[0].field, "name");
    }

    #[test]
    fn render_registry_error_json() {
        let json_err = serde_json::from_str::<serde_json::Value>("not json")
            .expect_err("malformed input must fail to parse");
        let expected = format!("invalid JSON: {json_err}");

        let rendered = render_registry_error(RegistryError::Json(json_err), "resource", None);

        assert_eq!(rendered.code(), Code::RuntimeSerializationFailed);
        assert_eq!(rendered.summary(), expected);
    }

    #[test]
    fn render_registry_error_not_found_uses_the_given_noun() {
        let rendered = render_registry_error(RegistryError::NotFound, "field", None);

        assert_eq!(rendered.summary(), "field not found");
    }
}
