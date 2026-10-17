//! Dump the clap command tree as JSON or markdown for docs and tooling.

use std::io::Write;
use std::path::PathBuf;

use clap::Command;

use crate::schema;

/// Serialization format for the CLI schema dump.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DumpCliFormat {
    Json,
    Markdown,
}

/// Dump the CLI command tree as JSON or markdown
///
/// Walks clap's in-memory definition of every command, subcommand, and flag
/// and writes a structured dump. Used to regenerate the website CLI reference
/// and by external tooling that needs the real surface area.
#[derive(clap::Args, Debug)]
#[command(name = "dump-cli", hide = true)]
pub(crate) struct DumpCliArgs {
    /// Output format
    #[arg(long, value_name = "FORMAT", default_value = "json")]
    pub format: DumpCliFormat,

    /// Write to this path instead of stdout
    #[arg(long, short = 'o', value_name = "PATH")]
    pub output: Option<PathBuf>,
}

impl DumpCliArgs {
    pub(crate) fn run(&self, cmd: &Command) -> crate::Result<()> {
        let body = match self.format {
            DumpCliFormat::Json => schema::schema_json(cmd)?,
            DumpCliFormat::Markdown => schema::schema_markdown(cmd),
        };

        if let Some(path) = &self.output {
            let mut file = std::fs::File::create(path).map_err(|e| {
                crate::CliError::new(
                    crate::Code::FileUnwritable,
                    format!("could not write {}", path.display()),
                )
                .with_detail(e.to_string())
            })?;
            write_body(&mut file, &body)?;
        } else {
            write_body(&mut std::io::stdout(), &body)?;
        }

        Ok(())
    }
}

fn write_body(writer: &mut impl Write, body: &str) -> crate::Result<()> {
    writer.write_all(body.as_bytes())?;
    if !body.ends_with('\n') {
        writer.write_all(b"\n")?;
    }
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;
    use crate::args::Cli;

    #[derive(Parser, Debug)]
    struct OnlyDumpCli {
        #[command(flatten)]
        args: DumpCliArgs,
    }

    #[test]
    fn the_derive_is_well_formed() {
        <DumpCliArgs as clap::Args>::augment_args(Command::new("dump-cli")).debug_assert();
    }

    #[test]
    fn format_defaults_to_json() {
        let args = OnlyDumpCli::try_parse_from(["dump-cli"])
            .expect("parse")
            .args;
        assert_eq!(args.format, DumpCliFormat::Json);
        assert!(args.output.is_none());
    }

    #[test]
    fn markdown_format_and_output_parse() {
        let args = OnlyDumpCli::try_parse_from([
            "dump-cli",
            "--format",
            "markdown",
            "--output",
            "/tmp/cli.md",
        ])
        .expect("parse")
        .args;
        assert_eq!(args.format, DumpCliFormat::Markdown);
        assert_eq!(
            args.output.as_deref(),
            Some(std::path::Path::new("/tmp/cli.md"))
        );
    }

    #[test]
    fn dump_cli_is_hidden_on_the_root_command() {
        let cmd = Cli::command();
        let dump = cmd
            .get_subcommands()
            .find(|c| c.get_name() == "dump-cli")
            .expect("dump-cli exists");
        assert!(dump.is_hide_set());
    }
}
