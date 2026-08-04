use std::fs;
use std::io::{self, Result};
use std::path::Path;
use std::process::Command;

use crate::output;

/// Usage examples appended to the end of `init --help`.
const EXAMPLES: &str = "\
Examples:
  charter init";

/// Scaffold a new Charter project
///
/// Prompts for an API name, creates a directory of that name, and writes a
/// compose.yaml with a Postgres service ready to start. Offers to initialize a
/// git repository, and reports whether Docker is on PATH.
///
/// This is the first command to run in an empty directory; `charter migrate`
/// and `charter serve` follow.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct InitArgs;

impl InitArgs {
    // sync entrypoint: dispatch stays uniform across subcommands
    //
    // `&self` is unused because `InitArgs` has no fields, but every
    // subcommand is dispatched as `args.run(&ctx)` — making this one an
    // associated function would break that uniformity for no gain.
    #[allow(clippy::unused_self)]
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> Result<()> {
        let cwd = std::env::current_dir()?;
        output::status(format_args!(
            "Initializing a new charter project in {}",
            cwd.display()
        ))?;

        let name = output::prompt("API name: ")?;
        let name = name.trim();
        if name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "API name cannot be empty",
            ));
        }

        let project_dir = cwd.join(name);
        if project_dir.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists", project_dir.display()),
            ));
        }
        fs::create_dir_all(&project_dir)?;
        output::status(format_args!("Created {}", project_dir.display()))?;

        write_compose(&project_dir, name)?;
        output::status(format_args!(
            "Wrote {}",
            project_dir.join("compose.yaml").display()
        ))?;

        maybe_git_init(&project_dir)?;
        check_docker()?;

        output::status(format_args!(
            "\nNext steps:\n  cd {name}\n  docker compose up -d\n  charter migrate\n  charter serve"
        ))?;
        Ok(())
    }
}

fn write_compose(dir: &Path, name: &str) -> Result<()> {
    let contents = format!(
        "services:\n  \
         postgres:\n    \
         image: postgres:17-alpine\n    \
         environment:\n      \
         POSTGRES_USER: {name}\n      \
         POSTGRES_PASSWORD: {name}\n      \
         POSTGRES_DB: {name}\n    \
         ports:\n      \
         - \"5432:5432\"\n    \
         volumes:\n      \
         - postgres_data:/var/lib/postgresql/data\n\
         volumes:\n  \
         postgres_data:\n"
    );
    fs::write(dir.join("compose.yaml"), contents)
}

fn maybe_git_init(dir: &Path) -> Result<()> {
    if !command_exists("git") {
        output::warn(format_args!("git not found on PATH; skipping repo init"))?;
        return Ok(());
    }
    let answer = output::prompt("Initialize a git repository in the new project? [Y/n]: ")?;
    let answer = answer.trim().to_lowercase();
    if !answer.is_empty() && answer != "y" && answer != "yes" {
        return Ok(());
    }
    let status = Command::new("git")
        .arg("init")
        .arg("--quiet")
        .current_dir(dir)
        .status()?;
    if status.success() {
        output::status(format_args!("Initialized git repository"))?;
    } else {
        output::warn(format_args!("git init failed with status {status}"))?;
    }
    Ok(())
}

fn check_docker() -> Result<()> {
    if command_exists("docker") {
        output::status(format_args!("docker found"))?;
    } else {
        output::warn(format_args!(
            "docker not found on PATH — install Docker to run the project's compose.yaml"
        ))?;
    }
    Ok(())
}

fn command_exists(cmd: &str) -> bool {
    Command::new(cmd)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}
