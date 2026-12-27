use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use laravel::process;
use laravel::testing::prelude::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "charter-new-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn command(&self) -> String {
        format!("new {}", self.path().display())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // INTENTIONAL: leftover scratch files are not actionable during Drop
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[laravel::test]
async fn declining_every_prompt_leaves_the_directory_alone(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    let processes = process::fake().prevent_stray_processes();

    app.command(&directory.command())
        .expects_confirmation("Create a compose.yaml file?", false)
        .expects_confirmation("Initialize a git repository?", false)
        .expects_confirmation("Copy .env.example to .env?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("No compose.yaml, so the database was not started.");

    processes.assert_nothing_ran();
    assert!(!directory.path().join("compose.yaml").exists());
    assert!(!directory.path().join(".env").exists());
    assert!(!directory.path().join(".env.example").exists());

    Ok(())
}

#[laravel::test]
async fn creating_compose_yaml_writes_postgres_credentials(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    let processes = process::fake().prevent_stray_processes();

    app.command(&directory.command())
        .expects_confirmation("Create a compose.yaml file?", true)
        .expects_confirmation("Initialize a git repository?", false)
        .expects_confirmation("Copy .env.example to .env?", false)
        .expects_confirmation("Start the database?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("Created compose.yaml.");

    let compose = std::fs::read_to_string(directory.path().join("compose.yaml")).unwrap();
    assert!(compose.contains("postgres:17-alpine"));
    assert!(compose.contains("POSTGRES_USER: pguser"));
    assert!(compose.contains("POSTGRES_PASSWORD: pgpassword"));
    assert!(compose.contains("POSTGRES_DB: pgdb"));
    assert!(compose.contains("\"5432:5432\""));
    assert!(!compose.contains("grafana"));
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn an_existing_compose_file_is_left_alone(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    std::fs::write(directory.path().join("compose.yaml"), "keep\n").unwrap();
    let processes = process::fake().prevent_stray_processes();

    app.command(&directory.command())
        .expects_confirmation("Initialize a git repository?", false)
        .expects_confirmation("Copy .env.example to .env?", false)
        .expects_confirmation("Start the database?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("compose.yaml already exists.");

    assert_eq!(
        std::fs::read_to_string(directory.path().join("compose.yaml")).unwrap(),
        "keep\n"
    );
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn initializing_git_runs_git_init_in_the_directory(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    let processes = process::fake().with("git *", "").prevent_stray_processes();

    app.command(&directory.command())
        .expects_confirmation("Create a compose.yaml file?", false)
        .expects_confirmation("Initialize a git repository?", true)
        .expects_confirmation("Copy .env.example to .env?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("Initialized a git repository.");

    processes.assert_ran_where(|process| {
        process.program() == "git" && process.arguments() == ["init"] && process.path() == directory.path()
    });

    Ok(())
}

#[laravel::test]
async fn an_existing_git_repository_is_left_alone(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    std::fs::create_dir(directory.path().join(".git")).unwrap();
    let processes = process::fake().prevent_stray_processes();

    app.command(&directory.command())
        .expects_confirmation("Create a compose.yaml file?", false)
        .expects_confirmation("Copy .env.example to .env?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("This directory is already a git repository.");

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn copying_the_example_env_fills_blank_secrets(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    std::fs::write(directory.path().join(".env.example"), "APP_NAME=Custom\nAPP_KEY=\n").unwrap();
    let processes = process::fake().prevent_stray_processes();

    app.command(&directory.command())
        .expects_confirmation("Create a compose.yaml file?", false)
        .expects_confirmation("Initialize a git repository?", false)
        .expects_confirmation("Copy .env.example to .env?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Copied .env.example to .env.");

    let env = std::fs::read_to_string(directory.path().join(".env")).unwrap();
    assert!(env.contains("APP_NAME=Custom"));
    assert!(
        env.lines()
            .any(|line| line.starts_with("APP_KEY=base64:") && line.len() > "APP_KEY=base64:".len())
    );
    assert!(
        env.lines()
            .any(|line| line.starts_with("CHARTER_LICENSE=base64:") && line.len() > "CHARTER_LICENSE=base64:".len())
    );
    assert!(env.lines().any(|line| {
        line.starts_with("CHARTER_WEBHOOK_SECRET=base64:") && line.len() > "CHARTER_WEBHOOK_SECRET=base64:".len()
    }));
    assert_eq!(
        std::fs::read_to_string(directory.path().join(".env.example")).unwrap(),
        "APP_NAME=Custom\nAPP_KEY=\n"
    );
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn a_missing_example_env_is_written_before_the_copy(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();

    app.command(&directory.command())
        .expects_confirmation("Create a compose.yaml file?", false)
        .expects_confirmation("Initialize a git repository?", false)
        .expects_confirmation("Copy .env.example to .env?", true)
        .await
        .assert_successful();

    let example = std::fs::read_to_string(directory.path().join(".env.example")).unwrap();
    let env = std::fs::read_to_string(directory.path().join(".env")).unwrap();
    assert!(example.contains("APP_NAME=Charter"));
    assert!(example.lines().any(|line| line.trim() == "APP_KEY="));
    assert!(example.lines().any(|line| line.trim() == "CHARTER_LICENSE="));
    assert!(example.lines().any(|line| line.trim() == "CHARTER_WEBHOOK_SECRET="));
    assert!(env.contains("APP_NAME=Charter"));
    assert!(env.lines().any(|line| line.starts_with("APP_KEY=base64:")));
    assert!(env.lines().any(|line| line.starts_with("CHARTER_LICENSE=base64:")));
    assert!(
        env.lines()
            .any(|line| line.starts_with("CHARTER_WEBHOOK_SECRET=base64:"))
    );

    Ok(())
}

#[laravel::test]
async fn an_existing_env_file_is_left_alone(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    std::fs::write(directory.path().join(".env"), "APP_KEY=base64:keep\n").unwrap();

    app.command(&directory.command())
        .expects_confirmation("Create a compose.yaml file?", false)
        .expects_confirmation("Initialize a git repository?", false)
        .await
        .assert_successful()
        .assert_error_output_contains(".env already exists.");

    assert_eq!(
        std::fs::read_to_string(directory.path().join(".env")).unwrap(),
        "APP_KEY=base64:keep\n"
    );

    Ok(())
}

#[laravel::test]
async fn starting_the_database_runs_docker_compose(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    std::fs::write(directory.path().join("compose.yaml"), "services: {}\n").unwrap();
    // Something must accept 5432 or `new` waits out the readiness timeout. Binding covers a
    // machine with no local Postgres; if the bind fails, one is already listening.
    let _listener = std::net::TcpListener::bind("127.0.0.1:5432").ok();
    let processes = process::fake().with("docker *", "").prevent_stray_processes();

    app.command(&directory.command())
        .expects_confirmation("Initialize a git repository?", false)
        .expects_confirmation("Copy .env.example to .env?", false)
        .expects_confirmation("Start the database?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Postgres is accepting connections.");

    processes.assert_ran_where(|process| {
        process.program() == "docker"
            && process.arguments() == ["compose", "up", "-d", "postgres"]
            && process.path() == directory.path()
    });

    Ok(())
}

#[laravel::test]
async fn a_missing_docker_binary_keeps_the_files(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    std::fs::write(directory.path().join("compose.yaml"), "services: {}\n").unwrap();
    let processes = process::fake()
        .with(
            "docker *",
            process::result().failed_to_start(std::io::ErrorKind::NotFound),
        )
        .prevent_stray_processes();

    app.command(&directory.command())
        .expects_confirmation("Initialize a git repository?", false)
        .expects_confirmation("Copy .env.example to .env?", false)
        .expects_confirmation("Start the database?", true)
        .await
        .assert_failed()
        .assert_error_output_contains("docker is not installed")
        .assert_error_output_contains("docker compose up -d postgres");

    assert_eq!(
        std::fs::read_to_string(directory.path().join("compose.yaml")).unwrap(),
        "services: {}\n"
    );
    processes.assert_ran("docker compose up -d postgres");

    Ok(())
}

#[laravel::test]
async fn a_missing_directory_is_created(app: Application) -> laravel::Result<()> {
    let parent = Scratch::new();
    let path = parent.path().join("example");

    app.command(&format!("new {}", path.display()))
        .expects_confirmation("Create a compose.yaml file?", false)
        .expects_confirmation("Initialize a git repository?", false)
        .expects_confirmation("Copy .env.example to .env?", false)
        .await
        .assert_successful()
        .assert_error_output_contains(&format!("Created {}.", path.canonicalize().unwrap_or(path).display()));

    assert!(parent.path().join("example").is_dir());

    Ok(())
}

#[laravel::test]
async fn a_path_that_is_a_file_is_an_error(app: Application) -> laravel::Result<()> {
    let directory = Scratch::new();
    let path = directory.path().join("example");
    std::fs::write(&path, "not a directory\n").unwrap();

    app.command(&format!("new {}", path.display()))
        .await
        .assert_failed()
        .assert_error_output_contains("is a file");

    Ok(())
}
