/// Usage examples shown at the end of `charter export --help`.
const EXAMPLES: &str = "\
Examples:
  charter export";

/// Export the live configuration to a file
///
/// Reconstructs the resources, fields, permissions, and webhooks currently in
/// the database named by DATABASE_URL as a YAML configuration file — the
/// inverse of `charter import`.
///
/// Use it to capture a running API's definition, check it into version
/// control, or re-apply it to another environment.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ExportArgs {}

impl ExportArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        // DATABASE_URL is read by the implementation that replaces this, via
        // `crate::settings::database_url()` — the same call every other
        // database-backed subcommand makes. Checking it here bought nothing
        // while the body is still unwritten.
        todo!()
    }
}
