use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use laravel::console::{Console, command};
use laravel::crypt::{Cipher, Encrypter};
use laravel::process::{Process, ProcessFailed};
use laravel::time::ToSpan;

use crate::console::error::{self, CliError, Code};

const ENV_EXAMPLE: &str = include_str!("../../.env.example");
const COMPOSE: &str = include_str!("templates/compose.yaml");

const COMPOSE_QUESTION: &str = "Create a compose.yaml file?";
const GIT_QUESTION: &str = "Initialize a git repository?";
const ENV_QUESTION: &str = "Copy .env.example to .env?";
const DATABASE_QUESTION: &str = "Start the database?";

/// Prepare a directory to run Charter: compose file, git repository, environment, and Postgres.
#[command("new")]
pub async fn new(
    /// Directory to prepare. Created when it does not exist. Defaults to the current directory.
    #[arg(required = false)]
    path: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let directory = target_directory(path).await?;
        if directory.created {
            console.success(format!("Created {}.", directory.path.display()));
        }
        let directory = directory.path;
        let compose = directory.join("compose.yaml");

        if is_file(&compose).await {
            console.info("compose.yaml already exists.");
        } else if console.confirm(COMPOSE_QUESTION).default(true).await? {
            write_file(&compose, COMPOSE).await?;
            console.success("Created compose.yaml.");
        }

        if path_exists(&directory.join(".git")).await {
            console.info("This directory is already a git repository.");
        } else if console.confirm(GIT_QUESTION).default(true).await? {
            run(&directory, &["git", "init"], 30.seconds()).await?;
            console.success("Initialized a git repository.");
        }

        if is_file(&directory.join(".env")).await {
            console.info(".env already exists.");
        } else if console.confirm(ENV_QUESTION).default(true).await? {
            copy_env(&directory).await?;
            console.success("Copied .env.example to .env.");
        }

        if !is_file(&compose).await {
            console.info("No compose.yaml, so the database was not started.");
        } else if console.confirm(DATABASE_QUESTION).default(true).await? {
            start_database(&directory).await?;
            console.success("Postgres is accepting connections.");
        }

        console.info("Run `charter` to start the server.");
        Ok(())
    }
    .await;

    error::exit(console, json, result)
}

struct TargetDirectory {
    path: PathBuf,
    created: bool,
}

async fn target_directory(directory: Option<String>) -> laravel::Result<TargetDirectory> {
    let Some(path) = directory else {
        let path = std::env::current_dir().map_err(|error| {
            laravel::Error::from(CliError::new(
                Code::FileNotFound,
                format!("could not find the working directory: {error}"),
            ))
        })?;
        return Ok(TargetDirectory { path, created: false });
    };

    let path = PathBuf::from(path);
    if is_file(&path).await {
        return Err(CliError::new(Code::FileExists, format!("{} is a file", path.display()))
            .next_step("Pass a directory path.")
            .into());
    }

    let created = !is_dir(&path).await;
    if created {
        tokio::fs::create_dir_all(&path).await.map_err(|error| {
            laravel::Error::from(CliError::new(
                Code::FileUnwritable,
                format!("could not create {}: {error}", path.display()),
            ))
        })?;
    }

    let path = tokio::fs::canonicalize(&path).await.map_err(|error| {
        laravel::Error::from(CliError::new(
            Code::FileUnreadable,
            format!("could not read {}: {error}", path.display()),
        ))
    })?;

    Ok(TargetDirectory { path, created })
}

async fn is_file(path: &Path) -> bool {
    tokio::fs::metadata(path).await.is_ok_and(|meta| meta.is_file())
}

async fn is_dir(path: &Path) -> bool {
    tokio::fs::metadata(path).await.is_ok_and(|meta| meta.is_dir())
}

async fn path_exists(path: &Path) -> bool {
    tokio::fs::try_exists(path).await.unwrap_or(false)
}

async fn copy_env(directory: &Path) -> laravel::Result<()> {
    let example = directory.join(".env.example");
    if !is_file(&example).await {
        write_file(&example, ENV_EXAMPLE).await?;
    }

    let contents = tokio::fs::read_to_string(&example).await.map_err(|error| {
        laravel::Error::from(CliError::new(
            Code::FileUnreadable,
            format!("could not read {}: {error}", example.display()),
        ))
    })?;

    write_file(&directory.join(".env"), &fill_empty_secrets(&contents)).await
}

/// Fill blank `APP_KEY`, `CHARTER_LICENSE`, and `CHARTER_WEBHOOK_SECRET` values. Keys that are already set stay put.
fn fill_empty_secrets(contents: &str) -> String {
    let contents = fill_empty_assignment(contents, "APP_KEY");
    let contents = fill_empty_assignment(&contents, "CHARTER_LICENSE");
    fill_empty_assignment(&contents, "CHARTER_WEBHOOK_SECRET")
}

fn fill_empty_assignment(contents: &str, name: &str) -> String {
    let prefix = format!("{name}=");
    let has_assignment = contents.lines().any(|line| line.trim().starts_with(&prefix));
    let has_empty = contents.lines().any(|line| line.trim() == prefix);
    if has_assignment && !has_empty {
        return contents.to_string();
    }

    let key = Encrypter::generate_key(Cipher::Aes256Cbc);
    let mut wrote = false;
    let mut lines: Vec<String> = contents
        .lines()
        .map(|line| {
            if !wrote && line.trim() == prefix {
                wrote = true;
                format!("{name}={key}")
            } else {
                line.to_string()
            }
        })
        .collect();

    if !wrote {
        lines.insert(0, format!("{name}={key}"));
    }

    let mut text = lines.join("\n");
    if contents.ends_with('\n') || contents.is_empty() {
        text.push('\n');
    }
    text
}

async fn start_database(directory: &Path) -> laravel::Result<()> {
    // The first Postgres image pull often outlasts the 60-second default...
    run(directory, &["docker", "compose", "up", "-d", "postgres"], 5.minutes()).await?;
    wait_for_postgres().await
}

async fn wait_for_postgres() -> laravel::Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if tokio::net::TcpStream::connect("127.0.0.1:5432").await.is_ok() {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(CliError::new(
                Code::DbConnectFailed,
                "Postgres did not accept connections on 127.0.0.1:5432",
            )
            .next_step("Run `docker compose up -d postgres` in this directory, then `charter`.")
            .into());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn run(
    directory: &Path,
    command: &[&str],
    timeout: impl Into<laravel::time::ZonedDateTimeArithmetic>,
) -> laravel::Result<()> {
    let result = Process::new(command.iter().copied())
        .path(directory)
        .timeout(timeout)
        .run()
        .await
        .map_err(|error| laravel::Error::from(program_error(command, &error)))?;

    result
        .ensure_successful()
        .map_err(|error| laravel::Error::from(program_failed(command, &error)))?;
    Ok(())
}

fn program_error(command: &[&str], error: &laravel::Error) -> CliError {
    let rendered = command.join(" ");
    let missing = error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|io| io.kind() == ErrorKind::NotFound);
    let summary = if missing {
        format!("{rendered} failed because {} is not installed", command[0])
    } else {
        format!("could not run {rendered}")
    };

    CliError::new(Code::RuntimeInternal, summary)
        .detail(error.to_string())
        .next_step(retry_step(command))
}

fn program_failed(command: &[&str], error: &ProcessFailed) -> CliError {
    CliError::new(Code::RuntimeInternal, format!("{} failed", command.join(" ")))
        .detail(error.to_string())
        .next_step(retry_step(command))
}

fn retry_step(command: &[&str]) -> String {
    if command.first() == Some(&"docker") {
        "Run `docker compose up -d postgres` in this directory, then `charter`.".to_string()
    } else {
        format!("Run `{}` in this directory.", command.join(" "))
    }
}

async fn write_file(path: &Path, contents: &str) -> laravel::Result<()> {
    tokio::fs::write(path, contents).await.map_err(|error| {
        laravel::Error::from(CliError::new(
            Code::FileUnwritable,
            format!("could not write {}: {error}", path.display()),
        ))
    })
}
