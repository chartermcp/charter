use std::io::Write;

use crate::output;

/// Usage examples shown at the end of `charter export --help`.
const EXAMPLES: &str = "\
Examples:
  charter export
  charter export --path ./out.toml
  CHARTER_EXPORT_PATH=./out.toml charter export";

/// Export the live configuration to a file
///
/// Reconstructs the resources, fields, permissions, and webhooks currently in
/// the database named by DATABASE_URL as a TOML configuration file — the
/// inverse of `charter import config`.
///
/// An existing file is never overwritten: the command fails instead, so a
/// stale export cannot silently replace a file you meant to keep.
///
/// Use it to capture a running API's definition, check it into version
/// control, or re-apply it to another environment.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ExportArgs {
    /// Path of the configuration file to write; must not already exist
    // `--path` and CHARTER_EXPORT_PATH both override the default. An existing
    // file is still refused: replacing one is the dev watcher's job.
    #[arg(
        long,
        value_name = "PATH",
        env = "CHARTER_EXPORT_PATH",
        default_value = "charter.toml"
    )]
    pub path: std::path::PathBuf,
}

impl ExportArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        let database_url = crate::settings::database_url()?;

        // Checked up front so the common mistake costs nothing before the
        // database is touched; `create_new` below re-checks atomically.
        if self.path.exists() {
            return Err(crate::CliError::new(
                crate::Code::FileExists,
                format!("{} already exists", self.path.display()),
            )
            .with_step("Pass a different --path.")
            .with_step("Or remove the existing file first."));
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = kernel::db::ConnectOptions::new(database_url);
            let pool = kernel::db::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;

            let store = kernel::registry_config::Store::new(pool.clone()).with_telemetry(ctx.telemetry());
            let cfg = match store.export().await {
                Ok(cfg) => cfg,
                Err(e) => {
                    return Err(crate::CliError::new(
                        crate::Code::DbQueryFailed,
                        "could not read the current configuration",
                    )
                    .with_detail(e.to_string()));
                }
            };

            let contents = match kernel::registry_config::to_toml(&cfg) {
                Ok(contents) => contents,
                Err(e) => {
                    return Err(crate::CliError::new(
                        crate::Code::RuntimeSerializationFailed,
                        "could not serialize the configuration",
                    )
                    .with_detail(e.to_string()));
                }
            };

            // Atomic form of the `exists()` check above: fails if anything
            // created the file while the export was running.
            let mut file = std::fs::File::create_new(&self.path)?;
            file.write_all(contents.as_bytes())?;
            file.flush()?;

            // Result, not status: a script invoking `export` needs the path.
            output::result(format_args!(
                "Exported the following:\n\t{} resource(s)\n\t{} field(s)\n\t{} permission(s)\n\t{} webhook(s)\nTo {}",
                cfg.resources.len(),
                cfg.fields.len(),
                cfg.permissions.len(),
                cfg.webhooks.len(),
                self.path.display(),
            ))?;

            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    /// Standalone parser so these tests don't need the whole `charter`
    /// command tree.
    #[derive(clap::Parser, Debug)]
    struct OnlyExport {
        #[command(flatten)]
        args: ExportArgs,
    }

    fn parse(argv: &[&str]) -> ExportArgs {
        OnlyExport::try_parse_from(argv).expect("parse").args
    }

    #[test]
    fn the_derive_is_well_formed() {
        <ExportArgs as clap::Args>::augment_args(clap::Command::new("export")).debug_assert();
    }

    #[test]
    fn the_path_defaults_to_charter_toml_unless_overridden() {
        let expected = std::env::var("CHARTER_EXPORT_PATH").map_or_else(
            |_| std::path::PathBuf::from("charter.toml"),
            std::path::PathBuf::from,
        );
        assert_eq!(parse(&["export"]).path, expected);
        assert_eq!(
            parse(&["export", "--path", "other.toml"]).path,
            std::path::PathBuf::from("other.toml")
        );
    }

    #[test]
    fn serializes_as_toml() {
        let cfg = kernel::registry_config::from_toml("[[resources]]\nname = \"posts\"\n").unwrap();
        let toml = kernel::registry_config::to_toml(&cfg).unwrap();
        assert_eq!(kernel::registry_config::from_toml(&toml).unwrap(), cfg);
    }
}
