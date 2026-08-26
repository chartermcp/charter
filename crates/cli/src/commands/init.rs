use std::fs;
use std::io::{self, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::output;

/// Usage examples appended to the end of `init --help`.
const EXAMPLES: &str = "\
Examples:
  charter init
  charter init my-api";

const COMPOSE_FILE: &str = "compose.yaml";
const ENV_FILE: &str = ".env";
const GITIGNORE_FILE: &str = ".gitignore";

/// Files `init` writes, refused rather than overwritten when already present.
/// `.gitignore` is not among them: it is merged instead, since the project may
/// already have one.
const GENERATED: [&str; 2] = [COMPOSE_FILE, ENV_FILE];

/// Fallback when an API name has no characters usable in a Postgres identifier.
const FALLBACK_SLUG: &str = "charter";

/// Scaffold a new Charter project
///
/// Writes a compose.yaml with a Postgres service ready to start, a .env
/// pointing at it, and a .gitignore that keeps the .env out of git, into PATH
/// or the current directory. Prompts for an API name, which becomes
/// CHARTER_API_NAME. Offers to initialize a git repository, and reports whether
/// Docker is on PATH.
///
/// This is the first command to run in an empty directory; `charter migrate`
/// and `charter serve` follow.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct InitArgs {
    /// Directory to scaffold, created if missing [default: the current directory]
    #[arg(value_name = "PATH")]
    path: Option<PathBuf>,
}

impl InitArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> Result<()> {
        let cwd = std::env::current_dir()?;
        let project_dir = resolve_dir(&cwd, self.path.as_deref());
        output::status(format_args!(
            "Initializing a new charter project in {}",
            project_dir.display()
        ))?;

        refuse_existing(&project_dir)?;

        let name = prompt_name(default_name(&project_dir).as_deref())?;
        let slug = slug(&name);

        if !project_dir.exists() {
            fs::create_dir_all(&project_dir)?;
            output::status(format_args!("Created {}", project_dir.display()))?;
        }

        write_file(&project_dir, COMPOSE_FILE, &render_compose(&slug))?;
        write_file(&project_dir, ENV_FILE, &render_env(&name, &slug))?;
        ignore_env_file(&project_dir)?;

        maybe_git_init(&project_dir)?;
        check_docker()?;

        let cd = match &self.path {
            Some(path) if project_dir != cwd => format!("  cd {}\n", path.display()),
            _ => String::new(),
        };
        // `charter mcp` and `charter dev` both apply the schema on startup,
        // so `charter migrate` isn't a step a new project has to take.
        output::status(format_args!(
            "\nNext steps:\n{cd}  docker compose up -d\n  \
             claude mcp add charter -- charter mcp   # then ask it to build your API\n  \
             charter dev"
        ))?;
        Ok(())
    }
}

fn resolve_dir(cwd: &Path, path: Option<&Path>) -> PathBuf {
    path.map_or_else(|| cwd.to_path_buf(), |path| cwd.join(path))
}

/// The directory's own name, offered as the default API name.
fn default_name(dir: &Path) -> Option<String> {
    dir.file_name()?.to_str().map(str::to_owned)
}

fn prompt_name(default: Option<&str>) -> Result<String> {
    let message = default.map_or_else(
        || "API name: ".to_owned(),
        |default| format!("API name [{default}]: "),
    );
    let answer = output::prompt(&message)?;
    let name = match (answer.trim(), default) {
        ("", Some(default)) => default.to_owned(),
        (answer, _) => answer.to_owned(),
    };

    if name.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "API name cannot be empty",
        ));
    }
    // The name goes into .env as a quoted value; a quote of its own would end
    // the value early and change what the rest of the line means.
    if name.contains('"') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "API name cannot contain a double quote",
        ));
    }
    Ok(name)
}

fn refuse_existing(dir: &Path) -> Result<()> {
    for file in GENERATED {
        let path = dir.join(file);
        if path.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists", path.display()),
            ));
        }
    }
    Ok(())
}

/// An API name reduced to something usable as a Postgres role and database
/// name unquoted: lowercase, no runs of separators, never leading with a digit.
fn slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_');
    match out.chars().next() {
        None => FALLBACK_SLUG.to_owned(),
        Some(first) if first.is_ascii_digit() => format!("_{out}"),
        Some(_) => out.to_owned(),
    }
}

fn render_compose(slug: &str) -> String {
    format!(
        "services:\n  \
         postgres:\n    \
         image: postgres:17-alpine\n    \
         environment:\n      \
         POSTGRES_USER: {slug}\n      \
         POSTGRES_PASSWORD: {slug}\n      \
         POSTGRES_DB: {slug}\n    \
         ports:\n      \
         - \"5432:5432\"\n    \
         volumes:\n      \
         - postgres_data:/var/lib/postgresql/data\n\n\
         volumes:\n  \
         postgres_data:\n"
    )
}

fn render_env(name: &str, slug: &str) -> String {
    format!(
        "# Charter environment settings. `charter` loads ./.env automatically.\n\n\
         # Matches the postgres service in compose.yaml.\n\
         DATABASE_URL=postgres://{slug}:{slug}@localhost:5432/{slug}\n\n\
         # Display name shown in the docs header.\n\
         CHARTER_API_NAME=\"{name}\"\n"
    )
}

/// Keep the generated `.env` — which holds the database password — out of git,
/// adding to an existing .gitignore rather than replacing it.
fn ignore_env_file(dir: &Path) -> Result<()> {
    let path = dir.join(GITIGNORE_FILE);
    let existing = match fs::read_to_string(&path) {
        Ok(existing) => existing,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let contents = format!("# Holds the database URL, so it stays local.\n{ENV_FILE}\n");
            return write_file(dir, GITIGNORE_FILE, &contents);
        }
        Err(e) => return Err(e),
    };

    if existing.lines().any(|line| line.trim() == ENV_FILE) {
        return Ok(());
    }
    let separator = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    fs::write(&path, format!("{existing}{separator}{ENV_FILE}\n"))?;
    output::status(format_args!("Added {ENV_FILE} to {}", path.display()))
}

fn write_file(dir: &Path, name: &str, contents: &str) -> Result<()> {
    let path = dir.join(name);
    fs::write(&path, contents)?;
    output::status(format_args!("Wrote {}", path.display()))
}

fn maybe_git_init(dir: &Path) -> Result<()> {
    if !command_exists("git") {
        output::warn(format_args!("git not found on PATH; skipping repo init"))?;
        return Ok(());
    }
    if dir.join(".git").exists() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_argument_scaffolds_the_current_directory() {
        let dir = resolve_dir(Path::new("/tmp/work"), None);

        assert_eq!(dir, Path::new("/tmp/work"));
    }

    #[test]
    fn a_relative_argument_resolves_against_the_current_directory() {
        let dir = resolve_dir(Path::new("/tmp/work"), Some(Path::new("my-api")));

        assert_eq!(dir, Path::new("/tmp/work/my-api"));
    }

    #[test]
    fn an_absolute_argument_is_used_as_is() {
        let dir = resolve_dir(Path::new("/tmp/work"), Some(Path::new("/srv/my-api")));

        assert_eq!(dir, Path::new("/srv/my-api"));
    }

    #[test]
    fn the_directory_name_is_the_default_api_name() {
        let name = default_name(Path::new("/tmp/dublin-rentals"));

        assert_eq!(name.as_deref(), Some("dublin-rentals"));
    }

    #[test]
    fn slug_lowercases_and_replaces_separators() {
        assert_eq!(slug("Dublin Rentals"), "dublin_rentals");
        assert_eq!(slug("My API — v2!"), "my_api_v2");
        assert_eq!(slug("  spaced  out  "), "spaced_out");
    }

    #[test]
    fn slug_never_starts_with_a_digit() {
        assert_eq!(slug("2026 Rentals"), "_2026_rentals");
    }

    #[test]
    fn slug_falls_back_when_nothing_usable_remains() {
        assert_eq!(slug("!!!"), FALLBACK_SLUG);
    }

    #[test]
    fn env_carries_the_api_name_verbatim_and_the_slug_in_the_url() {
        let env = render_env("Dublin Rentals", &slug("Dublin Rentals"));

        assert!(env.contains("CHARTER_API_NAME=\"Dublin Rentals\""), "{env}");
        assert!(
            env.contains(
                "DATABASE_URL=postgres://dublin_rentals:dublin_rentals@localhost:5432/dublin_rentals"
            ),
            "{env}"
        );
    }

    #[test]
    fn compose_uses_the_slug_for_postgres_credentials() {
        let compose = render_compose(&slug("Dublin Rentals"));

        assert!(
            compose.contains("POSTGRES_USER: dublin_rentals"),
            "{compose}"
        );
        assert!(compose.contains("POSTGRES_DB: dublin_rentals"), "{compose}");
    }

    /// An empty directory of its own for a test that touches the filesystem.
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("charter-init-{name}"));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn existing_generated_files_are_refused() {
        let dir = scratch_dir("refuse-existing");
        fs::write(dir.join(ENV_FILE), "DATABASE_URL=keep-me").unwrap();

        let err = refuse_existing(&dir).unwrap_err();

        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn a_gitignore_is_written_when_there_is_none() {
        let dir = scratch_dir("gitignore-new");

        ignore_env_file(&dir).unwrap();

        let contents = fs::read_to_string(dir.join(GITIGNORE_FILE)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(contents.lines().any(|line| line == ENV_FILE), "{contents}");
    }

    #[test]
    fn an_existing_gitignore_is_appended_to_not_replaced() {
        let dir = scratch_dir("gitignore-append");
        fs::write(dir.join(GITIGNORE_FILE), "target/").unwrap();

        ignore_env_file(&dir).unwrap();

        let contents = fs::read_to_string(dir.join(GITIGNORE_FILE)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(contents, "target/\n.env\n");
    }

    #[test]
    fn a_gitignore_already_listing_the_env_file_is_left_alone() {
        let dir = scratch_dir("gitignore-present");
        let original = "# secrets\n.env\ntarget/\n";
        fs::write(dir.join(GITIGNORE_FILE), original).unwrap();

        ignore_env_file(&dir).unwrap();

        let contents = fs::read_to_string(dir.join(GITIGNORE_FILE)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(contents, original);
    }
}
