//! `charter setup` — scaffold a new project's local dev environment.

mod clients;
mod templates;

use std::io::{self, BufRead, IsTerminal, Write};

use crate::Result;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use prompt::{Ask, Confirm};

use crate::{interactive, output};

/// Usage examples appended to the end of `setup --help`.
const EXAMPLES: &str = "\
Examples:
  charter setup
  charter setup my-api
  charter setup --yes";

const COMPOSE_FILE: &str = "compose.yaml";
const ENV_FILE: &str = ".env";
const GITIGNORE_FILE: &str = ".gitignore";
const REALM_FILE: &str = "deploy/keycloak/realm-charter-dev.json";

/// Fallback when an API name has no characters usable in a Postgres identifier.
const FALLBACK_SLUG: &str = "charter";

/// Set up a new Charter project
///
/// Writes a compose.yaml with Postgres and a Grafana/OTel stack ready to
/// start, a .env pointing at them, and a .gitignore that keeps the .env out
/// of git, into the directory given as PATH or the current one. Prompts for
/// an API name and for whether to include Keycloak for local OIDC testing,
/// offers to start a git repository, and prints the command that registers
/// the MCP server with any agent CLI found on this machine.
///
/// Safe to re-run: a file that already exists is left alone and reported as
/// skipped, unless --force is given. Run charter dev next.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct SetupArgs {
    /// Directory to set up, created if missing [default: the current directory]
    #[arg(value_name = "PATH")]
    path: Option<PathBuf>,

    /// Skip every prompt and take the default at each one
    #[arg(short, long)]
    yes: bool,

    /// Overwrite files that already exist instead of skipping them
    #[arg(long)]
    force: bool,
}

impl SetupArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> Result<()> {
        let cwd = env::current_dir()?;
        let project_dir = resolve_dir(&cwd, self.path.as_deref());
        output::status(format_args!(
            "Setting up a new charter project in {}",
            project_dir.display()
        ))?;

        let yes = effective_yes(self.yes)?;

        if !project_dir.exists() {
            fs::create_dir_all(&project_dir)?;
            output::status(format_args!("Created {}", project_dir.display()))?;
        }

        let name = resolve_name(yes, default_name(&project_dir).as_deref())?;
        let slug = slug(&name);

        let keycloak = confirm(yes, "Include Keycloak for local OIDC testing?", false)?;

        write_file(
            &project_dir,
            COMPOSE_FILE,
            &templates::render_compose(&slug, keycloak),
            self.force,
        )?;
        write_file(
            &project_dir,
            ENV_FILE,
            &templates::render_env(&name, &slug, keycloak),
            self.force,
        )?;
        if keycloak {
            write_file(&project_dir, REALM_FILE, templates::REALM_JSON, self.force)?;
        }
        ignore_env_file(&project_dir)?;

        if clients::on_path("docker") {
            output::status(format_args!("docker found"))?;
        } else {
            output::warn(format_args!(
                "docker not found on PATH — compose.yaml was written anyway; \
                 install Docker to run it"
            ))?;
        }

        maybe_git_init(&project_dir, yes)?;

        clients::report_registration_commands(&project_dir)?;
        print_next_steps(self.path.as_deref(), &project_dir, &cwd, keycloak)?;
        Ok(())
    }
}

/// A piped or non-interactive stdin can't answer prompts: every prompt here
/// falls through to its default on a closed stream, so without this guard a CI
/// run would silently self-answer every question with no diagnostic. Checked
/// once up front instead of per-prompt.
fn effective_yes(yes: bool) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !io::stdin().is_terminal() {
        output::status(format_args!(
            "stdin is not a terminal; proceeding as if --yes were passed"
        ))?;
        return Ok(true);
    }
    Ok(false)
}

fn resolve_dir(cwd: &Path, path: Option<&Path>) -> PathBuf {
    path.map_or_else(|| cwd.to_path_buf(), |path| cwd.join(path))
}

/// The directory's own name, offered as the default API name.
fn default_name(dir: &Path) -> Option<String> {
    dir.file_name()?.to_str().map(str::to_owned)
}

fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(crate::CliError::new(
            crate::Code::ArgsMissingRequired,
            "API name cannot be empty",
        )
        .with_step("Pass a name with `--name`, or accept the directory-name default."));
    }
    // The name goes into .env as a quoted value; a quote of its own would end
    // the value early and change what the rest of the line means.
    if name.contains('"') {
        return Err(crate::CliError::new(
            crate::Code::ConfigInvalidFile,
            "API name cannot contain a double quote",
        )
        .with_step("The name is written into .env as a quoted value; choose one without `\"`."));
    }
    Ok(())
}

/// The API name: taken from the directory name without prompting when `yes`,
/// otherwise prompted for with the directory name offered as the default.
fn resolve_name(yes: bool, default: Option<&str>) -> Result<String> {
    if yes {
        let name = default.map_or_else(|| FALLBACK_SLUG.to_owned(), str::to_owned);
        validate_name(&name)?;
        return Ok(name);
    }
    prompt_name(default)
}

fn prompt_name(default: Option<&str>) -> Result<String> {
    let (mut reader, mut writer) = interactive::streams();
    prompt_name_on(default, &mut reader, &mut writer)
}

fn prompt_name_on(
    default: Option<&str>,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> Result<String> {
    let ask = Ask::text("API name")
        .validate(|value: &String| validate_name(value).map_err(|e| e.to_string()));
    // A default bypasses the validator, so re-check whatever comes back.
    let ask = match default {
        Some(default) => ask.default(default.to_owned()),
        None => ask,
    };
    let name = interactive::ask(ask, reader, writer)?;
    validate_name(&name)?;
    Ok(name)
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

/// Keep the generated `.env` — which holds the database password — out of git,
/// adding to an existing .gitignore rather than replacing it.
fn ignore_env_file(dir: &Path) -> Result<()> {
    let path = dir.join(GITIGNORE_FILE);
    let existing = match fs::read_to_string(&path) {
        Ok(existing) => existing,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let contents = format!("# Holds the database URL, so it stays local.\n{ENV_FILE}\n");
            write_file(dir, GITIGNORE_FILE, &contents, false)?;
            return Ok(());
        }
        Err(e) => return Err(e.into()),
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

/// Write, skip an existing file, or overwrite it with `force`.
///
/// `name` may be a nested path (e.g. the Keycloak realm file), so the parent
/// is created recursively rather than assumed to exist.
fn write_file(dir: &Path, name: &str, contents: &str, force: bool) -> Result<bool> {
    let path = dir.join(name);
    if path.exists() && !force {
        output::status(format_args!("Skipped {} (already exists)", path.display()))?;
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, contents)?;
    output::status(format_args!("Wrote {}", path.display()))?;
    Ok(true)
}

fn confirm(yes: bool, question: &str, default: bool) -> Result<bool> {
    if yes {
        return Ok(default);
    }
    let (mut reader, mut writer) = interactive::streams();
    interactive::confirm(
        Confirm::new(question).default(default),
        &mut reader,
        &mut writer,
    )
}

fn maybe_git_init(dir: &Path, yes: bool) -> Result<()> {
    if !clients::on_path("git") {
        output::warn(format_args!("git not found on PATH; skipping repo init"))?;
        return Ok(());
    }
    if dir.join(".git").exists() {
        return Ok(());
    }
    if !confirm(yes, "Initialize a git repository in the new project?", true)? {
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

fn print_next_steps(
    path_arg: Option<&Path>,
    project_dir: &Path,
    cwd: &Path,
    keycloak: bool,
) -> Result<()> {
    let cd = match path_arg {
        Some(path) if project_dir != cwd => format!("  cd {}\n", path.display()),
        _ => String::new(),
    };
    let keycloak_line = if keycloak {
        "  docker compose --profile keycloak up -d\n"
    } else {
        ""
    };
    // `charter mcp` and `charter dev` both apply the schema on startup,
    // so `charter migrate` isn't a step a new project has to take.
    output::status(format_args!(
        "\nNext steps:\n{cd}  docker compose up -d\n{keycloak_line}  charter dev"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_argument_sets_up_the_current_directory() {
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

    /// An empty directory of its own for a test that touches the filesystem.
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("charter-setup-{name}"));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap();
        dir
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

    #[test]
    fn write_file_writes_when_missing_and_returns_true() {
        let dir = scratch_dir("write-missing");

        let wrote = write_file(&dir, "compose.yaml", "hello", false).unwrap();

        let contents = fs::read_to_string(dir.join("compose.yaml")).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(wrote);
        assert_eq!(contents, "hello");
    }

    #[test]
    fn write_file_skips_an_existing_file_without_force_and_returns_false() {
        let dir = scratch_dir("write-skip");
        fs::write(dir.join("compose.yaml"), "original").unwrap();

        let wrote = write_file(&dir, "compose.yaml", "changed", false).unwrap();

        let contents = fs::read_to_string(dir.join("compose.yaml")).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(!wrote);
        assert_eq!(contents, "original");
    }

    #[test]
    fn write_file_overwrites_an_existing_file_with_force() {
        let dir = scratch_dir("write-force");
        fs::write(dir.join("compose.yaml"), "original").unwrap();

        let wrote = write_file(&dir, "compose.yaml", "changed", true).unwrap();

        let contents = fs::read_to_string(dir.join("compose.yaml")).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(wrote);
        assert_eq!(contents, "changed");
    }

    #[test]
    fn write_file_creates_missing_parent_directories_for_a_nested_name() {
        let dir = scratch_dir("write-nested");

        let wrote = write_file(&dir, "deploy/keycloak/realm.json", "{}", false).unwrap();

        let contents = fs::read_to_string(dir.join("deploy/keycloak/realm.json")).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(wrote);
        assert_eq!(contents, "{}");
    }

    fn input(text: &str) -> io::Cursor<Vec<u8>> {
        io::Cursor::new(text.as_bytes().to_vec())
    }

    #[test]
    fn an_empty_answer_takes_the_offered_name() {
        let mut out = Vec::new();

        let name = prompt_name_on(Some("my-api"), &mut input("\n"), &mut out).unwrap();

        assert_eq!(name, "my-api");
        assert_eq!(String::from_utf8(out).unwrap(), "API name [my-api]: ");
    }

    #[test]
    fn a_typed_answer_wins_over_the_offered_name() {
        let mut out = Vec::new();

        let name =
            prompt_name_on(Some("my-api"), &mut input("Dublin Rentals\n"), &mut out).unwrap();

        assert_eq!(name, "Dublin Rentals");
    }

    #[test]
    fn a_name_with_a_double_quote_is_reprompted_rather_than_written_to_env() {
        let mut out = Vec::new();

        let name = prompt_name_on(None, &mut input("my \"api\"\nmy api\n"), &mut out).unwrap();

        assert_eq!(name, "my api");
        assert!(
            String::from_utf8(out).unwrap().contains("double quote"),
            "the rejection should say why"
        );
    }

    #[test]
    fn confirm_with_yes_returns_the_default_without_reading_stdin() {
        assert!(confirm(true, "question", true).unwrap());
        assert!(!confirm(true, "question", false).unwrap());
    }

    #[test]
    fn validate_name_rejects_an_empty_name() {
        let err = validate_name("").unwrap_err();

        assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    }

    #[test]
    fn validate_name_rejects_a_name_containing_a_double_quote() {
        let err = validate_name("my \"api\"").unwrap_err();

        assert_eq!(err.code(), crate::Code::ConfigInvalidFile);
    }

    #[test]
    fn validate_name_accepts_an_ordinary_name() {
        assert!(validate_name("Dublin Rentals").is_ok());
    }

    /// Catches a malformed derive under `cargo test` rather than at first run.
    #[test]
    fn the_derive_is_well_formed() {
        <SetupArgs as clap::Args>::augment_args(clap::Command::new("setup")).debug_assert();
    }
}
