use std::process::Command;

use tempfile::TempDir;

use crate::support::{Cli, World};

#[tokio::test]
async fn mcp_instructions_print_client_registration_commands() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world.cli(["mcp:instructions"]).await;

    // Assert
    output.assert_success();
    assert!(output.stdout.contains("claude mcp add charter --"));
    assert!(output.stdout.contains("codex mcp add charter --"));
    assert!(output.stdout.contains("mcp:stdio"));
    assert!(output.stdout.contains("/mcp endpoint"));
}

#[tokio::test]
async fn license_status_reports_a_private_local_host() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let table = world.cli(["license:status"]).await;
    let json = world.cli_with(Cli::new(["license:status"]).json()).await;

    // Assert
    table.assert_success();
    assert!(table.stdout.contains("private"));
    assert!(table.stdout.contains("local"));
    json.assert_success();
    let body = json.json();
    assert_eq!(body["host_class"], "private");
    assert_eq!(body["status"], "local");
}

#[test]
fn version_prints_the_charter_version_without_postgres() {
    // Arrange
    let workdir = TempDir::new().expect("temp workdir");
    let version = env!("CARGO_PKG_VERSION");

    for flag in ["--version", "-V", "-v --version"] {
        // Act
        let output = Command::new(env!("CARGO_BIN_EXE_charter"))
            .current_dir(workdir.path())
            .args(flag.split_whitespace())
            .env_clear()
            .output()
            .expect("spawn charter");

        // Assert
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "charter {flag} exited {:?}: stdout:\n{stdout}\nstderr:\n{stderr}",
            output.status.code()
        );
        assert_eq!(stdout, format!("charter {version}\n"), "charter {flag}");
        assert!(stderr.is_empty(), "charter {flag} stderr:\n{stderr}");
        assert!(!stdout.contains("Laravel for Rust"));
    }
}

#[test]
fn version_command_prints_the_charter_version_without_postgres() {
    // Arrange
    let workdir = TempDir::new().expect("temp workdir");
    let version = env!("CARGO_PKG_VERSION");

    // Act
    let output = Command::new(env!("CARGO_BIN_EXE_charter"))
        .current_dir(workdir.path())
        .arg("version")
        .env_clear()
        .output()
        .expect("spawn charter");

    // Assert
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "charter version exited {:?}: stdout:\n{stdout}\nstderr:\n{stderr}",
        output.status.code()
    );
    assert!(stdout.starts_with(&format!("charter {version}\n")), "stdout:\n{stdout}");
    assert!(!stdout.contains("db.connect_failed"), "stdout:\n{stdout}");
    assert!(!stderr.contains("db.connect_failed"), "stderr:\n{stderr}");
}

#[test]
fn version_command_prints_no_logs_when_postgres_is_unreachable() {
    // Arrange
    let workdir = TempDir::new().expect("temp workdir");
    let version = env!("CARGO_PKG_VERSION");

    // Act
    let output = Command::new(env!("CARGO_BIN_EXE_charter"))
        .current_dir(workdir.path())
        .args(["version", "--json"])
        .env_clear()
        .env("DATABASE_URL", "postgres://charter@127.0.0.1:1/charter")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .output()
        .expect("spawn charter");

    // Assert
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "charter version exited {:?}: stdout:\n{stdout}\nstderr:\n{stderr}",
        output.status.code()
    );
    let body: serde_json::Value = serde_json::from_slice(&output.stdout).expect("version JSON");
    assert_eq!(body["version"], version);
    assert!(stderr.is_empty(), "stderr:\n{stderr}");
}
