//! JSON output writer shared by every `charter` command group's `--json`
//! flag.

use serde::Serialize;

/// Serialize `value` as pretty JSON on stdout.
pub(crate) fn print(value: &impl Serialize) -> std::io::Result<()> {
    serde_json::to_string_pretty(value)
        .map_err(std::io::Error::other)
        .and_then(|t| crate::output::result(format_args!("{t}")))
}
