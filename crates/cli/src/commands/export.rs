use std::io::Write;

use crate::output;

/// Usage examples shown at the end of `charter export --help`.
const EXAMPLES: &str = "\
Examples:
  charter export --path ./charter.toml
  charter export --path ./charter.yaml --format yaml
  CHARTER_EXPORT_PATH=./charter.toml charter export";

/// Serialization format for the exported configuration file.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    Yaml,
    Toml,
}

impl ExportFormat {
    /// Serialize `cfg` in this format.
    fn serialize(self, cfg: &config::Config) -> config::Result<String> {
        match self {
            Self::Yaml => config::to_yaml(cfg),
            Self::Toml => config::to_toml(cfg),
        }
    }
}

/// Export the live configuration to a file
///
/// Reconstructs the resources, fields, permissions, and webhooks currently in
/// the database named by DATABASE_URL as a TOML configuration file — the
/// inverse of `charter import`. Pass --format yaml for YAML instead.
///
/// An existing file is never overwritten: the command fails instead, so a
/// stale export cannot silently replace a file you meant to keep.
///
/// Use it to capture a running API's definition, check it into version
/// control, or re-apply it to another environment.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ExportArgs {
    /// Path of the configuration file to write; must not already exist
    #[arg(long, value_name = "PATH", env = "CHARTER_EXPORT_PATH")]
    pub path: std::path::PathBuf,

    /// Output format
    // Not an `Option`: TOML is the format `export` writes unless told
    // otherwise, so the default lives in the clap definition where `--help`
    // can show it rather than in `run`.
    #[arg(
        long,
        value_name = "FORMAT",
        env = "CHARTER_EXPORT_FORMAT",
        default_value = "toml"
    )]
    pub format: ExportFormat,
}

impl ExportArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        let database_url = crate::settings::database_url()?;

        // Checked before the database is touched so the common mistake — a
        // path that is already there — costs nothing and reports nothing but
        // itself. The write below re-checks atomically with `create_new`,
        // which is what actually closes the window between the two.
        if self.path.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!(
                    "{} already exists; pass a different --path or remove it first",
                    self.path.display()
                ),
            ));
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;

            let cfg = match config::export(&pool).await {
                Ok(cfg) => cfg,
                Err(e) => {
                    return Err(std::io::Error::other(e));
                }
            };

            let contents = match self.format.serialize(&cfg) {
                Ok(contents) => contents,
                Err(e) => {
                    return Err(std::io::Error::other(e));
                }
            };

            // `create_new` is the atomic form of the `exists()` check above:
            // it fails with `AlreadyExists` if anything created the file while
            // the export was running, so this command can only ever write a
            // file it created itself.
            let mut file = std::fs::File::create_new(&self.path)?;
            file.write_all(contents.as_bytes())?;
            file.flush()?;

            // Result, not status: the path is what a script invoking `export`
            // needs back — the file it can now read or commit.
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
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use clap::Parser;

    use super::*;

    /// Standalone parser so the flag defaults can be exercised without the
    /// whole `charter` command tree (and its global flags) in the way.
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
    fn the_format_defaults_to_toml() {
        assert_eq!(
            parse(&["export", "--path", "charter.yaml"]).format,
            ExportFormat::Toml,
            "the path's extension does not choose the format; the default does"
        );
    }

    #[test]
    fn the_format_flag_overrides_the_default() {
        assert_eq!(
            parse(&["export", "--path", "out.txt", "--format", "yaml"]).format,
            ExportFormat::Yaml
        );
    }

    #[test]
    fn serializes_in_the_requested_format() {
        let cfg = config::from_yaml("resources:\n  - name: posts\n").unwrap();

        let yaml = ExportFormat::Yaml.serialize(&cfg).unwrap();
        assert_eq!(config::from_yaml(&yaml).unwrap(), cfg);

        let toml = ExportFormat::Toml.serialize(&cfg).unwrap();
        assert_eq!(config::from_toml(&toml).unwrap(), cfg);
    }
}
