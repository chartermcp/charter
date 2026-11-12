//! The CLI's error type: a code, a summary, an optional cause, per-field
//! detail, and concrete next steps.
//!
//! Every command returns [`crate::Result`], so a failure carries enough
//! structure to render either as an indented block for a person or as one JSON
//! object for a script. [`Code`] also decides the process exit code, so a
//! caller can branch on the class of failure without parsing text.

use std::fmt;

use serde::Serialize;

/// What kind of failure this is. Drives both the printed code and the exit
/// code, so the two can never disagree.
///
/// The `db.*` variants use the dotted form of the server's own error strings
/// (`crates/server/src/handlers/metadata/error.rs`) so the same constraint
/// failure is recognisable whether it surfaced over HTTP or here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// A required argument was not given and could not be asked for.
    ArgsMissingRequired,
    /// A destructive command was run without its `--yes` confirmation.
    ArgsConfirmationRequired,

    /// A required environment variable is unset.
    ConfigMissingEnv,
    /// An environment variable is set to something unparseable.
    ConfigInvalidEnv,
    /// The env file named by `--env-file` could not be read.
    ConfigEnvFileUnreadable,
    /// An env file line is not `KEY=VALUE`.
    ConfigEnvFileMalformed,
    /// A config file failed to parse or validate.
    ConfigInvalidFile,
    /// TLS flags were incomplete, conflicting, or carried unparseable PEM.
    ConfigInvalidTls,

    /// The database could not be reached.
    DbConnectFailed,
    /// A query failed for a reason with no more specific code.
    DbQueryFailed,
    /// A schema migration failed.
    DbMigrationFailed,
    /// A unique constraint rejected the write.
    DbConflict,
    /// A foreign key points at a row that does not exist.
    DbForeignKeyViolation,
    /// A `NOT NULL` column was left empty.
    DbMissingField,
    /// A check constraint rejected the value.
    DbCheckViolation,
    /// The name collides with Charter's own reserved table prefix.
    DbReservedPrefix,
    /// A jsonb key or path is not addressable.
    DbInvalidJsonKey,

    /// A record failed validation; see the per-field detail.
    RegistryInvalid,
    /// The registry has no such record.
    RegistryNotFound,
    /// Metadata committed but the table or index behind it did not.
    RegistryProvisioningIncomplete,
    /// Something else changed the record while this command ran.
    RegistryConcurrentModification,
    /// A field definition is still bound to one or more resources.
    RegistryBound,

    /// A name or id given on the command line matched nothing.
    LookupNotFound,

    /// A file the command needs does not exist.
    FileNotFound,
    /// A file the command would write already exists.
    FileExists,
    /// A file exists but could not be read.
    FileUnreadable,
    /// A file could not be written.
    FileUnwritable,
    /// A path is not valid UTF-8.
    FileInvalidPath,

    /// A CSV or spreadsheet file could not be parsed.
    ImportParseFailed,
    /// The workbook has no sheet by that name.
    ImportSheetNotFound,
    /// A column's header or contents can't become a field.
    ImportUnusableColumn,
    /// The file references a resource it does not declare.
    ImportUndeclaredResource,
    /// One or more rows failed validation.
    ImportRowInvalid,
    /// The file has more rows than one import allows.
    ImportRowLimit,

    /// Password hashing failed.
    AuthHashFailed,

    /// The person answering the prompts cancelled.
    PromptCancelled,
    /// Input ended before every question was answered.
    PromptInputEnded,
    /// A prompt could not be run.
    PromptFailed,

    /// `charter upgrade` will not replace a binary another installer owns.
    UpgradePackageManager,
    /// A development-only command was run against a production environment.
    RuntimeProductionRefused,
    /// Rendering output as JSON failed.
    RuntimeSerializationFailed,
    /// Anything without a more specific code.
    RuntimeInternal,
}

impl Code {
    /// Every code, for the exhaustiveness test and the documented code table.
    pub const ALL: &'static [Self] = &[
        Self::ArgsMissingRequired,
        Self::ArgsConfirmationRequired,
        Self::ConfigMissingEnv,
        Self::ConfigInvalidEnv,
        Self::ConfigEnvFileUnreadable,
        Self::ConfigEnvFileMalformed,
        Self::ConfigInvalidFile,
        Self::ConfigInvalidTls,
        Self::DbConnectFailed,
        Self::DbQueryFailed,
        Self::DbMigrationFailed,
        Self::DbConflict,
        Self::DbForeignKeyViolation,
        Self::DbMissingField,
        Self::DbCheckViolation,
        Self::DbReservedPrefix,
        Self::DbInvalidJsonKey,
        Self::RegistryInvalid,
        Self::RegistryNotFound,
        Self::RegistryProvisioningIncomplete,
        Self::RegistryConcurrentModification,
        Self::RegistryBound,
        Self::LookupNotFound,
        Self::FileNotFound,
        Self::FileExists,
        Self::FileUnreadable,
        Self::FileUnwritable,
        Self::FileInvalidPath,
        Self::ImportParseFailed,
        Self::ImportSheetNotFound,
        Self::ImportUnusableColumn,
        Self::ImportUndeclaredResource,
        Self::ImportRowInvalid,
        Self::ImportRowLimit,
        Self::AuthHashFailed,
        Self::PromptCancelled,
        Self::PromptInputEnded,
        Self::PromptFailed,
        Self::UpgradePackageManager,
        Self::RuntimeProductionRefused,
        Self::RuntimeSerializationFailed,
        Self::RuntimeInternal,
    ];

    /// The dotted code as printed and as emitted under `--json`.
    // No `_` fallback: a new variant must fail to compile rather than
    // silently inherit another code.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ArgsMissingRequired => "args.missing_required",
            Self::ArgsConfirmationRequired => "args.confirmation_required",
            Self::ConfigMissingEnv => "config.missing_env",
            Self::ConfigInvalidEnv => "config.invalid_env",
            Self::ConfigEnvFileUnreadable => "config.env_file_unreadable",
            Self::ConfigEnvFileMalformed => "config.env_file_malformed",
            Self::ConfigInvalidFile => "config.invalid_file",
            Self::ConfigInvalidTls => "config.invalid_tls",
            Self::DbConnectFailed => "db.connect_failed",
            Self::DbQueryFailed => "db.query_failed",
            Self::DbMigrationFailed => "db.migration_failed",
            Self::DbConflict => "db.conflict",
            Self::DbForeignKeyViolation => "db.foreign_key_violation",
            Self::DbMissingField => "db.missing_field",
            Self::DbCheckViolation => "db.check_violation",
            Self::DbReservedPrefix => "db.reserved_prefix",
            Self::DbInvalidJsonKey => "db.invalid_json_key",
            Self::RegistryInvalid => "registry.invalid",
            Self::RegistryNotFound => "registry.not_found",
            Self::RegistryProvisioningIncomplete => "registry.provisioning_incomplete",
            Self::RegistryConcurrentModification => "registry.concurrent_modification",
            Self::RegistryBound => "registry.bound",
            Self::LookupNotFound => "lookup.not_found",
            Self::FileNotFound => "file.not_found",
            Self::FileExists => "file.exists",
            Self::FileUnreadable => "file.unreadable",
            Self::FileUnwritable => "file.unwritable",
            Self::FileInvalidPath => "file.invalid_path",
            Self::ImportParseFailed => "import.parse_failed",
            Self::ImportSheetNotFound => "import.sheet_not_found",
            Self::ImportUnusableColumn => "import.unusable_column",
            Self::ImportUndeclaredResource => "import.undeclared_resource",
            Self::ImportRowInvalid => "import.row_invalid",
            Self::ImportRowLimit => "import.row_limit",
            Self::AuthHashFailed => "auth.hash_failed",
            Self::PromptCancelled => "prompt.cancelled",
            Self::PromptInputEnded => "prompt.input_ended",
            Self::PromptFailed => "prompt.failed",
            Self::UpgradePackageManager => "upgrade.package_manager",
            Self::RuntimeProductionRefused => "runtime.production_refused",
            Self::RuntimeSerializationFailed => "runtime.serialization_failed",
            Self::RuntimeInternal => "runtime.internal",
        }
    }

    /// The process exit code for this class of failure.
    ///
    /// `2` matches what clap exits with on a parse failure, so a mistyped
    /// flag and a missing argument agree.
    // No `_` fallback, same reasoning as `as_str`.
    pub const fn exit(self) -> u8 {
        match self {
            Self::ArgsMissingRequired => 2,

            Self::LookupNotFound | Self::RegistryNotFound | Self::FileNotFound => 3,

            Self::DbConflict | Self::RegistryConcurrentModification | Self::FileExists => 4,

            Self::ConfigMissingEnv
            | Self::ConfigInvalidEnv
            | Self::ConfigEnvFileUnreadable
            | Self::ConfigEnvFileMalformed
            | Self::ConfigInvalidFile
            | Self::ConfigInvalidTls => 5,

            Self::ArgsConfirmationRequired
            | Self::UpgradePackageManager
            | Self::RuntimeProductionRefused => 6,

            Self::PromptCancelled | Self::PromptInputEnded => 7,

            Self::DbConnectFailed
            | Self::DbQueryFailed
            | Self::DbMigrationFailed
            | Self::DbForeignKeyViolation
            | Self::DbMissingField
            | Self::DbCheckViolation
            | Self::DbReservedPrefix
            | Self::DbInvalidJsonKey
            | Self::RegistryInvalid
            | Self::RegistryProvisioningIncomplete
            | Self::RegistryBound
            | Self::FileUnreadable
            | Self::FileUnwritable
            | Self::FileInvalidPath
            | Self::ImportParseFailed
            | Self::ImportSheetNotFound
            | Self::ImportUnusableColumn
            | Self::ImportUndeclaredResource
            | Self::ImportRowInvalid
            | Self::ImportRowLimit
            | Self::AuthHashFailed
            | Self::PromptFailed
            | Self::RuntimeSerializationFailed
            | Self::RuntimeInternal => 1,
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A CLI failure: what went wrong, why, and what to do about it.
///
/// Boxed because this is the `Err` of nearly every function in the crate, and
/// an unboxed payload would trip clippy's `result_large_err`.
#[derive(Debug)]
pub struct CliError(Box<Inner>);

#[derive(Debug)]
struct Inner {
    code: Code,
    /// One line, lowercase, no trailing period — the `error[code]: ` headline.
    summary: String,
    /// The underlying message, a path, or a constraint name.
    detail: Option<String>,
    fields: Vec<kernel::validation::FieldError>,
    /// Concrete remedies, in the order worth trying them.
    next_steps: Vec<String>,
}

impl CliError {
    /// Start a new error. Add detail and next steps with the `with_*` builders.
    pub fn new(code: Code, summary: impl Into<String>) -> Self {
        Self(Box::new(Inner {
            code,
            summary: summary.into(),
            detail: None,
            fields: Vec::new(),
            next_steps: Vec::new(),
        }))
    }

    /// Attach the underlying cause, printed under the headline.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.0.detail = Some(detail.into());
        self
    }

    /// Attach one remedy. Call repeatedly; order is preserved.
    #[must_use]
    pub fn with_step(mut self, step: impl Into<String>) -> Self {
        self.0.next_steps.push(step.into());
        self
    }

    /// Attach the per-field failures behind a validation error.
    #[must_use]
    pub fn with_fields(mut self, fields: Vec<kernel::validation::FieldError>) -> Self {
        self.0.fields = fields;
        self
    }

    /// A failure that has no more specific code yet. Takes anything
    /// printable, so `.map_err(CliError::internal)` works on any error type.
    pub(crate) fn internal(message: impl fmt::Display) -> Self {
        Self::new(Code::RuntimeInternal, message.to_string())
    }

    /// A name or id given on the command line that matched nothing.
    /// `list_command` is the command that shows what does exist, which is
    /// almost always what the caller wants next.
    pub(crate) fn not_found(summary: impl Into<String>, list_command: &str) -> Self {
        Self::new(Code::LookupNotFound, summary)
            .with_step(format!("Run `{list_command}` to see what exists."))
    }

    pub const fn code(&self) -> Code {
        self.0.code
    }

    pub fn summary(&self) -> &str {
        &self.0.summary
    }

    pub fn detail(&self) -> Option<&str> {
        self.0.detail.as_deref()
    }

    pub fn fields(&self) -> &[kernel::validation::FieldError] {
        &self.0.fields
    }

    pub fn next_steps(&self) -> &[String] {
        &self.0.next_steps
    }

    /// The process exit code for this failure.
    pub fn exit_code(&self) -> std::process::ExitCode {
        std::process::ExitCode::from(self.0.code.exit())
    }

    /// The indented block a person reads. No color, matching the rest of this
    /// CLI's output; structure comes from indentation alone.
    pub fn render_human(&self) -> String {
        let mut lines = vec![format!("error[{}]: {}", self.0.code, self.0.summary)];

        if let Some(detail) = &self.0.detail {
            lines.extend(detail.lines().map(|line| format!("  {line}")));
        }

        lines.extend(
            self.0
                .fields
                .iter()
                .map(|f| format!("  {}: {} ({})", f.field, f.message, f.code)),
        );

        if !self.0.next_steps.is_empty() {
            lines.push(String::new());
            lines.push("  next steps:".to_owned());
            lines.extend(
                self.0
                    .next_steps
                    .iter()
                    .enumerate()
                    .map(|(i, step)| format!("    {}. {step}", i + 1)),
            );
        }

        lines.join("\n")
    }

    /// The single-line JSON object a script reads. One line rather than
    /// pretty-printed, so a failure is one record in a log.
    ///
    /// Falls back to a hand-built object if serialization somehow fails, since
    /// the process is exiting either way and a caller parsing `--json` should
    /// still get JSON.
    pub fn render_json(&self) -> String {
        serde_json::to_string(&self.as_json()).unwrap_or_else(|_| {
            format!(
                r#"{{"error":{{"code":"{}","summary":"could not serialize the error","detail":null,"fields":[],"next_steps":[],"exit_code":1}}}}"#,
                self.0.code
            )
        })
    }

    fn as_json(&self) -> Envelope<'_> {
        Envelope {
            error: Body {
                code: self.0.code.as_str(),
                summary: &self.0.summary,
                detail: self.0.detail.as_deref(),
                fields: self
                    .0
                    .fields
                    .iter()
                    .map(|f| JsonField {
                        field: &f.field,
                        code: f.code,
                        message: &f.message,
                    })
                    .collect(),
                next_steps: &self.0.next_steps,
                exit_code: self.0.code.exit(),
            },
        }
    }
}

/// `{"error": {...}}` — a single object, not the server's `{"errors": [...]}`
/// array: one invocation fails once, and there is no HTTP status to report.
#[derive(Serialize)]
struct Envelope<'a> {
    error: Body<'a>,
}

// Null-valued keys stay present rather than being skipped, matching the
// success shapes in `commands/*/json.rs`.
#[derive(Serialize)]
struct Body<'a> {
    code: &'static str,
    summary: &'a str,
    detail: Option<&'a str>,
    fields: Vec<JsonField<'a>>,
    next_steps: &'a [String],
    exit_code: u8,
}

#[derive(Serialize)]
struct JsonField<'a> {
    field: &'a str,
    code: &'static str,
    message: &'a str,
}

/// The summary alone, so anything still formatting an error with `{}` reads
/// the way it did before this type existed.
impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.summary)
    }
}

impl std::error::Error for CliError {}

/// Lets a bare `?` on `output::result(...)`, `fs::*` and
/// `tokio::runtime::Builder::build()` keep working inside a
/// [`crate::Result`] function.
impl From<std::io::Error> for CliError {
    fn from(err: std::io::Error) -> Self {
        // `ErrorKind` is `#[non_exhaustive]`, so the wildcard is required.
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "std::io::ErrorKind is non_exhaustive"
        )]
        let code = match err.kind() {
            std::io::ErrorKind::NotFound => Code::FileNotFound,
            std::io::ErrorKind::AlreadyExists => Code::FileExists,
            std::io::ErrorKind::PermissionDenied => Code::FileUnreadable,
            _ => Code::RuntimeInternal,
        };
        Self::new(code, err.to_string())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(err: serde_json::Error) -> Self {
        Self::new(Code::RuntimeSerializationFailed, "could not render JSON")
            .with_detail(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, code: &'static str, message: &str) -> kernel::validation::FieldError {
        kernel::validation::FieldError {
            field: name.to_owned(),
            code,
            message: message.to_owned(),
        }
    }

    #[test]
    fn every_code_has_a_distinct_dotted_string() {
        let mut seen: Vec<&str> = Code::ALL.iter().map(|c| c.as_str()).collect();
        let count = seen.len();
        seen.sort_unstable();
        seen.dedup();

        assert_eq!(seen.len(), count, "duplicate code strings");
        for code in Code::ALL {
            let text = code.as_str();
            assert!(text.contains('.'), "{text} is not namespaced");
            assert!(
                text.chars()
                    .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_'),
                "{text} is not lowercase dotted snake_case"
            );
        }
    }

    /// Keeps `docs/cli-errors.md` honest: a new variant has to be given a row
    /// there, with the exit code it actually maps to.
    #[test]
    fn every_code_is_documented_with_its_exit_code() {
        let reference = include_str!("../../../docs/cli-errors.md");

        for code in Code::ALL {
            let row = format!("| `{}` | {} |", code.as_str(), code.exit());

            assert!(
                reference.contains(&row),
                "docs/cli-errors.md is missing the row `{row}`"
            );
        }
    }

    #[test]
    fn every_code_exits_non_zero_and_within_the_documented_set() {
        for code in Code::ALL {
            let exit = code.exit();

            assert!(
                (1..=7).contains(&exit),
                "{code} exits {exit}, outside the documented 1-7"
            );
        }
    }

    #[test]
    fn exit_codes_group_by_failure_class() {
        assert_eq!(Code::ArgsMissingRequired.exit(), 2);
        assert_eq!(Code::LookupNotFound.exit(), 3);
        assert_eq!(Code::DbConflict.exit(), 4);
        assert_eq!(Code::ConfigMissingEnv.exit(), 5);
        assert_eq!(Code::ArgsConfirmationRequired.exit(), 6);
        assert_eq!(Code::PromptCancelled.exit(), 7);
        assert_eq!(Code::DbConnectFailed.exit(), 1);
    }

    #[test]
    fn an_error_with_nothing_attached_renders_as_one_line() {
        let err = CliError::new(Code::RuntimeInternal, "something went wrong");

        assert_eq!(
            err.render_human(),
            "error[runtime.internal]: something went wrong"
        );
    }

    #[test]
    fn detail_and_next_steps_render_as_an_indented_block() {
        let err = CliError::new(Code::DbConnectFailed, "could not reach the database")
            .with_detail("connection refused (os error 61)")
            .with_step("Start Postgres, then re-run.")
            .with_step("Check DATABASE_URL in .env.");

        assert_eq!(
            err.render_human(),
            "error[db.connect_failed]: could not reach the database\n  \
             connection refused (os error 61)\n\n  \
             next steps:\n    1. Start Postgres, then re-run.\n    2. Check DATABASE_URL in .env."
        );
    }

    #[test]
    fn a_multi_line_detail_keeps_every_line_indented() {
        let err = CliError::new(Code::ImportUndeclaredResource, "undeclared resources")
            .with_detail("posts\ncomments");

        assert_eq!(
            err.render_human(),
            "error[import.undeclared_resource]: undeclared resources\n  posts\n  comments"
        );
    }

    #[test]
    fn field_errors_keep_the_field_message_code_layout() {
        let err = CliError::new(Code::RegistryInvalid, "invalid resource").with_fields(vec![
            field(
                "name",
                "invalid_identifier",
                "contains invalid character `P`",
            ),
            field(
                "description",
                "max_length",
                "must be at most 4096 characters",
            ),
        ]);

        assert_eq!(
            err.render_human(),
            "error[registry.invalid]: invalid resource\n  \
             name: contains invalid character `P` (invalid_identifier)\n  \
             description: must be at most 4096 characters (max_length)"
        );
    }

    #[test]
    fn json_carries_the_code_fields_and_next_steps() {
        let err = CliError::new(Code::RegistryInvalid, "invalid resource")
            .with_fields(vec![field(
                "name",
                "invalid_identifier",
                "contains invalid character `P`",
            )])
            .with_step("Use lowercase letters, digits and underscores.");

        let value: serde_json::Value =
            serde_json::from_str(&err.render_json()).expect("render_json must emit valid JSON");
        let body = &value["error"];

        assert_eq!(body["code"], "registry.invalid");
        assert_eq!(body["summary"], "invalid resource");
        assert_eq!(body["detail"], serde_json::Value::Null);
        assert_eq!(body["exit_code"], 1);
        assert_eq!(body["fields"][0]["field"], "name");
        assert_eq!(body["fields"][0]["code"], "invalid_identifier");
        assert_eq!(
            body["fields"][0]["message"],
            "contains invalid character `P`"
        );
        assert_eq!(
            body["next_steps"][0],
            "Use lowercase letters, digits and underscores."
        );
    }

    #[test]
    fn json_keeps_null_and_empty_keys_present() {
        let err = CliError::new(Code::RuntimeInternal, "boom");

        let value: serde_json::Value =
            serde_json::from_str(&err.render_json()).expect("render_json must emit valid JSON");
        // `serde_json::Value` sorts keys, so this is the set, not the order.
        let keys: Vec<&str> = value["error"]
            .as_object()
            .expect("error must be an object")
            .keys()
            .map(String::as_str)
            .collect();

        assert_eq!(
            keys,
            [
                "code",
                "detail",
                "exit_code",
                "fields",
                "next_steps",
                "summary"
            ]
        );
        assert_eq!(value["error"]["detail"], serde_json::Value::Null);
        assert_eq!(value["error"]["fields"], serde_json::json!([]));
        assert_eq!(value["error"]["next_steps"], serde_json::json!([]));
    }

    #[test]
    fn json_is_a_single_line() {
        let err = CliError::new(Code::DbConnectFailed, "could not reach the database")
            .with_detail("connection refused")
            .with_step("Start Postgres.");

        assert!(!err.render_json().contains('\n'), "{}", err.render_json());
    }

    #[test]
    fn io_error_kinds_map_to_file_codes() {
        let cases = [
            (std::io::ErrorKind::NotFound, Code::FileNotFound),
            (std::io::ErrorKind::AlreadyExists, Code::FileExists),
            (std::io::ErrorKind::PermissionDenied, Code::FileUnreadable),
            (std::io::ErrorKind::UnexpectedEof, Code::RuntimeInternal),
        ];

        for (kind, expected) in cases {
            let err = CliError::from(std::io::Error::from(kind));

            assert_eq!(err.code(), expected, "{kind:?}");
        }
    }

    #[test]
    fn io_error_conversion_keeps_the_original_message() {
        let err = CliError::from(std::io::Error::other("the original message"));

        assert_eq!(err.summary(), "the original message");
    }

    #[test]
    fn display_is_the_summary_alone() {
        let err = CliError::new(Code::DbConnectFailed, "could not reach the database")
            .with_detail("connection refused");

        assert_eq!(err.to_string(), "could not reach the database");
    }
}
