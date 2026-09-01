//! JSON output writer shared by every `charter` command group's `--json`
//! flag.

use serde::Serialize;

/// Serialize `value` as pretty JSON on stdout.
pub(crate) fn print(value: &impl Serialize) -> crate::Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    crate::output::result(format_args!("{text}"))
}
