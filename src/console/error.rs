//! Structured CLI failures: dotted codes, exit status, human and `--json` shapes.

use std::fmt::Write as _;
use std::io::ErrorKind;

use laravel::console::{Console, PromptError};
use laravel::model::ModelNotFound;
use serde_json::{Value, json};

use crate::actions::ledger::LedgerError;

/// Stable failure class for a CLI command.
///
/// Every variant has a row in `docs/errors.md`. `as_str` and `exit_code` are exhaustive.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Code {
    ArgsConfirmationRequired,
    AssistantUnavailable,
    ConfigInvalidFile,
    DbConflict,
    DbConnectFailed,
    RegistryInvalid,
    RegistryNotFound,
    RegistryBound,
    LookupNotFound,
    FileNotFound,
    FileExists,
    FileUnreadable,
    FileUnwritable,
    ImportParseFailed,
    ImportUndeclaredResource,
    PromptCancelled,
    PromptInputEnded,
    PromptFailed,
    RuntimeSerializationFailed,
    RuntimeInternal,
}

impl Code {
    /// Dotted code string, e.g. `lookup.not_found`.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ArgsConfirmationRequired => "args.confirmation_required",
            Self::AssistantUnavailable => "assistant.unavailable",
            Self::ConfigInvalidFile => "config.invalid_file",
            Self::DbConflict => "db.conflict",
            Self::DbConnectFailed => "db.connect_failed",
            Self::RegistryInvalid => "registry.invalid",
            Self::RegistryNotFound => "registry.not_found",
            Self::RegistryBound => "registry.bound",
            Self::LookupNotFound => "lookup.not_found",
            Self::FileNotFound => "file.not_found",
            Self::FileExists => "file.exists",
            Self::FileUnreadable => "file.unreadable",
            Self::FileUnwritable => "file.unwritable",
            Self::ImportParseFailed => "import.parse_failed",
            Self::ImportUndeclaredResource => "import.undeclared_resource",
            Self::PromptCancelled => "prompt.cancelled",
            Self::PromptInputEnded => "prompt.input_ended",
            Self::PromptFailed => "prompt.failed",
            Self::RuntimeSerializationFailed => "runtime.serialization_failed",
            Self::RuntimeInternal => "runtime.internal",
        }
    }

    /// Process exit code for this failure class.
    pub(crate) const fn exit_code(self) -> u8 {
        match self {
            Self::ArgsConfirmationRequired => 6,
            Self::AssistantUnavailable | Self::ConfigInvalidFile | Self::DbConnectFailed => 5,
            Self::DbConflict | Self::FileExists => 4,
            Self::LookupNotFound | Self::RegistryNotFound | Self::FileNotFound => 3,
            Self::PromptCancelled | Self::PromptInputEnded => 7,
            Self::RegistryInvalid
            | Self::RegistryBound
            | Self::FileUnreadable
            | Self::FileUnwritable
            | Self::ImportParseFailed
            | Self::ImportUndeclaredResource
            | Self::PromptFailed
            | Self::RuntimeSerializationFailed
            | Self::RuntimeInternal => 1,
        }
    }

    /// Every variant, for catalog tests.
    #[cfg(test)]
    const ALL: &'static [Self] = &[
        Self::ArgsConfirmationRequired,
        Self::AssistantUnavailable,
        Self::ConfigInvalidFile,
        Self::DbConflict,
        Self::DbConnectFailed,
        Self::RegistryInvalid,
        Self::RegistryNotFound,
        Self::RegistryBound,
        Self::LookupNotFound,
        Self::FileNotFound,
        Self::FileExists,
        Self::FileUnreadable,
        Self::FileUnwritable,
        Self::ImportParseFailed,
        Self::ImportUndeclaredResource,
        Self::PromptCancelled,
        Self::PromptInputEnded,
        Self::PromptFailed,
        Self::RuntimeSerializationFailed,
        Self::RuntimeInternal,
    ];
}

/// One field-level validation failure under `registry.invalid`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ValidationField {
    pub name: String,
    pub message: String,
    pub code: String,
}

/// A structured CLI failure ready to print and exit.
#[derive(Clone, Debug)]
#[must_use = "construct a CliError, then return it with `?` or pass it to emit"]
pub(crate) struct CliError {
    pub code: Code,
    pub summary: String,
    pub detail: Option<String>,
    pub fields: Vec<ValidationField>,
    pub next_steps: Vec<String>,
}

impl CliError {
    pub(crate) fn new(code: Code, summary: impl Into<String>) -> Self {
        Self {
            code,
            summary: summary.into(),
            detail: None,
            fields: Vec::new(),
            next_steps: Vec::new(),
        }
    }

    #[must_use = "builder methods return a modified CliError"]
    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    #[must_use = "builder methods return a modified CliError"]
    pub(crate) fn next_step(mut self, step: impl Into<String>) -> Self {
        self.next_steps.push(step.into());
        self
    }

    pub(crate) fn exit_code(&self) -> u8 {
        self.code.exit_code()
    }

    /// Human form for stderr.
    pub(crate) fn to_human(&self) -> String {
        let mut out = format!("error[{}]: {}", self.code.as_str(), self.summary);

        if let Some(detail) = &self.detail {
            for line in detail.lines() {
                out.push('\n');
                out.push_str("  ");
                out.push_str(line);
            }
        }

        for field in &self.fields {
            out.push('\n');
            out.push_str("  ");
            out.push_str(&field.name);
            out.push_str(": ");
            out.push_str(&field.message);
            out.push_str(" (");
            out.push_str(&field.code);
            out.push(')');
        }

        if !self.next_steps.is_empty() {
            out.push_str("\n\n  next steps:");
            for (index, step) in self.next_steps.iter().enumerate() {
                write!(out, "\n    {}. {step}", index + 1).expect("writing to a String cannot fail");
            }
        }

        out
    }

    /// Single-line JSON object for stderr under `--json`.
    pub(crate) fn to_json_line(&self) -> String {
        let fields: Vec<Value> = self
            .fields
            .iter()
            .map(|field| {
                json!({
                    "name": field.name,
                    "message": field.message,
                    "code": field.code,
                })
            })
            .collect();

        json!({
            "error": {
                "code": self.code.as_str(),
                "summary": self.summary,
                "detail": self.detail,
                "fields": fields,
                "next_steps": self.next_steps,
                "exit_code": self.exit_code(),
            }
        })
        .to_string()
    }

    /// Print to stderr and return the process exit code.
    pub(crate) fn emit(&self, console: &mut Console, json: bool) -> u8 {
        let exit = self.exit_code();
        if json {
            console.error(self.to_json_line());
        } else {
            console.error(self.to_human());
        }
        exit
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.summary)
    }
}

impl std::error::Error for CliError {}

/// Exit status already printed by a nested command. `exit` returns it without printing again.
#[derive(Debug)]
pub(crate) struct Emitted(pub u8);

impl std::fmt::Display for Emitted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "cli error already emitted")
    }
}

impl std::error::Error for Emitted {}

/// Turn a nested command's exit status into `Ok(())` or an [`Emitted`] error.
pub(crate) fn propagate(code: u8) -> laravel::Result<()> {
    if code == 0 { Ok(()) } else { Err(Emitted(code).into()) }
}

/// Map a command body result to a structured stderr failure and exit status.
///
/// Await the body into a local first, then call this, so `console` is only
/// borrowed after the body finishes.
pub(crate) fn exit(console: &mut Console, json: bool, result: laravel::Result<()>) -> laravel::Result<u8> {
    match result {
        Ok(()) => Ok(0),
        Err(error) => {
            if let Some(Emitted(code)) = error.downcast_ref::<Emitted>() {
                return Ok(*code);
            }
            if let Some(cli) = error.downcast_ref::<CliError>() {
                return Ok(cli.emit(console, json));
            }
            Ok(map_error(&error).emit(console, json))
        }
    }
}

/// Classify a `laravel::Error` into a `CliError`.
pub(crate) fn map_error(error: &laravel::Error) -> CliError {
    if let Some(cli) = error.downcast_ref::<CliError>() {
        return cli.clone();
    }

    if let Some(prompt) = error.downcast_ref::<PromptError>() {
        return map_prompt(prompt);
    }

    if let Some(ledger) = error.downcast_ref::<LedgerError>() {
        return map_ledger(ledger);
    }

    if error.downcast_ref::<ModelNotFound>().is_some() {
        return CliError::new(Code::LookupNotFound, error.to_string())
            .next_step("List what exists with the matching `ls` or `list` command.");
    }

    if let Some(io) = error.downcast_ref::<std::io::Error>() {
        return map_io(io, &error.to_string());
    }

    let message = format!("{error:#}");
    if let Some(cli) = map_db_connect(&message) {
        return cli;
    }

    map_message(&message)
}

/// Connection / DSN failures from the pool or driver (including boot-time auto-migrate).
pub(crate) fn map_db_connect(message: &str) -> Option<CliError> {
    let lower = message.to_ascii_lowercase();
    let connection_misconfigured = lower.contains("database connection")
        && (lower.contains("isn't defined") || lower.contains("unsupported") || lower.contains("disabled driver"));
    let pool_or_driver = lower.contains("couldn't acquire a connection")
        || lower.contains("failed to connect")
        || lower.contains("connection refused")
        || (lower.contains("database") && lower.contains("invalid configuration"));

    if !(pool_or_driver || connection_misconfigured) {
        return None;
    }

    let summary = message
        .split(": ")
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(message);

    let mut cli = CliError::new(Code::DbConnectFailed, summary);
    if message != summary {
        cli = cli.detail(message);
    }

    Some(
        cli.next_step("Check `DB_*` / `DATABASE_URL` in `.env` and that Postgres is reachable.")
            .next_step("Set `CHARTER_AUTO_MIGRATE=false` if you only need commands that skip the database."),
    )
}

fn map_prompt(prompt: &PromptError) -> CliError {
    match prompt {
        PromptError::Cancelled => {
            CliError::new(Code::PromptCancelled, "prompt cancelled").next_step("The CLI wrote nothing.")
        }
        PromptError::NonInteractive(_) => CliError::new(Code::PromptInputEnded, prompt.to_string())
            .next_step("Pass the arguments on the command line instead. `--json` never prompts."),
        // Foreign #[non_exhaustive]-style surface: new PromptError variants fall through here.
        _ => CliError::new(Code::PromptFailed, prompt.to_string()).detail(prompt.to_string()),
    }
}

fn map_ledger(error: &LedgerError) -> CliError {
    let summary = error.to_string();
    match error {
        LedgerError::InvalidTime { .. } => {
            CliError::new(Code::RegistryInvalid, summary).next_step("Fix the fields listed.")
        }
        LedgerError::InvalidEntryId { .. }
        | LedgerError::EntryNotFound { .. }
        | LedgerError::EntryAmbiguous { .. }
        | LedgerError::RecordNotFound { .. }
        | LedgerError::RecordAmbiguous { .. }
        | LedgerError::RoleNotFound { .. }
        | LedgerError::ResourceNotFound { .. }
        | LedgerError::UserNotFound { .. } => CliError::new(Code::LookupNotFound, summary)
            .next_step("List what exists with the matching `list` or `ls` command."),
    }
}

fn map_io(io: &std::io::Error, summary: &str) -> CliError {
    match io.kind() {
        ErrorKind::NotFound => CliError::new(Code::FileNotFound, summary).next_step("Check the path."),
        ErrorKind::PermissionDenied => {
            CliError::new(Code::FileUnreadable, summary).next_step("Check file permissions.")
        }
        ErrorKind::AlreadyExists => {
            CliError::new(Code::FileExists, summary).next_step("Pass a different `--path`, or remove the file first.")
        }
        _ => CliError::new(Code::RuntimeInternal, summary).detail(io.to_string()),
    }
}

/// Last-resort classification for plain `Error::msg` strings from shared actions.
fn map_message(message: &str) -> CliError {
    let lower = message.to_ascii_lowercase();

    if lower.contains("could not parse") {
        return CliError::new(Code::ImportParseFailed, message).next_step("Check the file is valid TOML.");
    }

    if lower.contains("undeclared") || lower.contains("unknown resource") || lower.contains("unknown field") {
        return CliError::new(Code::ImportUndeclaredResource, message)
            .next_step("Add the missing `[[fields]]` / `[[resources]]` entry, or drop the reference.");
    }

    if lower.contains("invalid config") {
        return CliError::new(Code::RegistryInvalid, message).next_step("Fix the fields listed.");
    }

    if lower.contains("still bound") || lower.contains("is bound to") {
        return CliError::new(Code::RegistryBound, message)
            .next_step("Detach the field from each resource, then retry.");
    }

    if lower.contains("is not attached") || lower.contains("planned permission no longer exists") {
        return CliError::new(Code::RegistryNotFound, message)
            .next_step("List what exists with the matching `list` command.");
    }

    if lower.contains("already taken") || lower.contains("already exists") || lower.contains("already attached") {
        return CliError::new(Code::DbConflict, message).next_step("Choose another name, or view the existing record.");
    }

    if lower.contains("cannot be empty")
        || lower.contains("characters")
        || lower.contains("valid email")
        || lower.contains("password must")
        || lower.contains("passwords do not match")
        || lower.contains("letters, digits")
        || lower.contains("reserved")
        || lower.contains("invalid content type")
        || lower.contains("unsupported filter")
        || lower.contains("unknown action")
        || lower.contains("unknown validation")
        || lower.contains("not allowed for field")
        || lower.contains("must be a json array")
        || lower.contains("provide at least one")
        || lower.contains("description cannot")
    {
        return CliError::new(Code::RegistryInvalid, message).next_step("Fix the fields listed.");
    }

    if lower.contains("serialize") || lower.contains("serialization") {
        return CliError::new(Code::RuntimeSerializationFailed, message);
    }

    CliError::new(Code::RuntimeInternal, message).next_step("If you can reproduce it, please open an issue.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_has_a_docs_row() {
        let docs = include_str!("../../docs/errors.md");
        for code in Code::ALL {
            let needle = format!("`{}`", code.as_str());
            assert!(
                docs.contains(&needle),
                "docs/errors.md is missing a row for {}",
                code.as_str()
            );
        }
    }

    #[test]
    fn human_form_matches_the_documented_shape() {
        let error = CliError::new(Code::LookupNotFound, "no ledger entry starts with `ffff`")
            .detail("prefix matched nothing")
            .next_step("List entries with `charter ledger:list`.");

        let human = error.to_human();
        assert!(human.starts_with("error[lookup.not_found]: no ledger entry starts with `ffff`"));
        assert!(human.contains("  prefix matched nothing"));
        assert!(human.contains("  next steps:"));
        assert!(human.contains("    1. List entries with `charter ledger:list`."));
    }

    #[test]
    fn json_form_keeps_null_and_empty_arrays() {
        let error = CliError::new(Code::DbConflict, "role `editor` already exists");
        let value: Value = serde_json::from_str(&error.to_json_line()).unwrap();
        let body = &value["error"];
        assert_eq!(body["code"], "db.conflict");
        assert_eq!(body["summary"], "role `editor` already exists");
        assert!(body["detail"].is_null());
        assert_eq!(body["fields"], json!([]));
        assert_eq!(body["next_steps"], json!([]));
        assert_eq!(body["exit_code"], 4);
    }

    #[test]
    fn typed_cli_error_round_trips_through_exit_mapping() {
        let error = CliError::new(Code::ArgsConfirmationRequired, "pass --yes to confirm")
            .next_step("Re-run with `--yes` once you have read what it removes.");
        let mapped = map_error(&error.into());
        assert_eq!(mapped.code, Code::ArgsConfirmationRequired);
        assert_eq!(mapped.exit_code(), 6);
    }

    #[test]
    fn ledger_errors_map_without_substring_matching() {
        let missing = map_error(
            &LedgerError::EntryNotFound {
                prefix: String::from("ffff"),
            }
            .into(),
        );
        assert_eq!(missing.code, Code::LookupNotFound);
        assert!(missing.summary.contains("ffff"));

        let invalid = map_error(
            &LedgerError::InvalidTime {
                raw: String::from("nope"),
            }
            .into(),
        );
        assert_eq!(invalid.code, Code::RegistryInvalid);
    }

    #[test]
    fn pool_acquire_failures_map_to_connect_failed() {
        let message = "couldn't acquire a connection to database `postgres`: invalid configuration";
        let cli = map_db_connect(message).expect("classified");
        assert_eq!(cli.code, Code::DbConnectFailed);
        assert_eq!(cli.exit_code(), 5);
        assert!(cli.summary.contains("couldn't acquire a connection"));
        assert!(cli.to_human().starts_with("error[db.connect_failed]:"));
    }
}
