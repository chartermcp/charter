//! What the server refuses to do at startup, and what it survives once running:
//! the signing-key policy `charter serve`/`charter dev` enforce, and a panicking
//! handler becoming a 500 rather than taking the process (and the embedded
//! worker's job leases) with it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::routing::get;
use integration_tests::{PrivateDatabase, private_postgres};
use kernel::db::Pool;
use serde_json::Value;
use server::{AuthConfig, OAuthProviders};

/// How long a child `charter` process gets to exit, or to start listening.
const CHILD_TIMEOUT: Duration = Duration::from_secs(60);

/// A signing key of the operator's own, long enough for `AuthConfig` to accept.
const OPERATOR_KEY_LEN: usize = 64;

/// Absolute path to the debug `charter` binary.
///
/// `CARGO_BIN_EXE_charter` is out of reach — the binary is in the root package, not
/// this one — and `cargo nextest run` only builds test harnesses. Prefer an existing
/// `target/debug/charter` (`just test` prebuilds it). If missing, one process builds
/// under a file lock so parallel nextest workers do not stampede cargo.
fn charter_binary() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(resolve_charter_binary).as_path()
}

fn debug_target_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        return PathBuf::from(dir).join("debug");
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/debug")
}

fn resolve_charter_binary() -> PathBuf {
    let debug_dir = debug_target_dir();
    let conventional = debug_dir.join("charter");
    if conventional.is_file() {
        return conventional;
    }

    std::fs::create_dir_all(&debug_dir).expect("create target/debug");
    let lock_path = debug_dir.join(".charter-bin.lock");
    let _build_lock = acquire_charter_bin_build_lock(&lock_path, &conventional);

    if conventional.is_file() {
        return conventional;
    }

    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .current_dir(&workspace)
        .args([
            "build",
            "-p",
            "charter",
            "--locked",
            "--message-format",
            "json-render-diagnostics",
        ])
        .output()
        .expect("run `cargo build -p charter`");
    assert!(
        output.status.success(),
        "`cargo build -p charter --locked` failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let messages = String::from_utf8_lossy(&output.stdout);
    if let Some(from_cargo) = charter_executable(&messages) {
        return from_cargo;
    }
    assert!(
        conventional.is_file(),
        "cargo built charter but neither the artifact message nor {} exists",
        conventional.display()
    );
    conventional
}

/// Cross-process mutex for a one-off `cargo build -p charter` under nextest.
///
/// `std::fs::File::lock` needs Rust 1.89; the workspace MSRV is lower, so we use
/// `create_new` on a lock file and remove it when the guard drops.
struct CharterBinBuildLock {
    path: PathBuf,
    file: Option<std::fs::File>,
}

impl Drop for CharterBinBuildLock {
    fn drop(&mut self) {
        // Only the process that created the lock file may remove it.
        if self.file.take().is_some() {
            let _unused = std::fs::remove_file(&self.path);
        }
    }
}

fn acquire_charter_bin_build_lock(lock_path: &Path, binary: &Path) -> CharterBinBuildLock {
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(lock_path)
        {
            Ok(file) => {
                return CharterBinBuildLock {
                    path: lock_path.to_path_buf(),
                    file: Some(file),
                };
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                // Another process may have finished the build while we waited.
                if binary.is_file() {
                    return CharterBinBuildLock {
                        path: lock_path.to_path_buf(),
                        // No lock file of our own; Drop must not delete a peer's lock.
                        file: None,
                    };
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for another test to build charter"
                );
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => panic!(
                "create charter bin lock at {}: {error}",
                lock_path.display()
            ),
        }
    }
}

/// Pick the `charter` binary out of cargo's `--message-format json` stream.
fn charter_executable(messages: &str) -> Option<PathBuf> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|msg| msg["reason"] == "compiler-artifact" && msg["target"]["name"] == "charter")
        .and_then(|msg| msg["executable"].as_str().map(PathBuf::from))
}

/// A private database with the schema applied, plus the URL a child process can
/// reach it on. The guard must outlive both the pool and any child.
async fn postgres() -> (Pool, String, PrivateDatabase) {
    let db = private_postgres().await;
    let url = db.url().to_owned();
    let pool = Pool::Postgres(db.pool().clone());
    (pool, url, db)
}

/// A `charter` invocation against `database_url` with nothing inherited from the
/// developer's shell, so a stray `APP_ENV` or `.env` can't decide the outcome.
fn charter(database_url: &str) -> Command {
    let mut cmd = Command::new(charter_binary());
    cmd.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd.env("DATABASE_URL", database_url)
        .env("CHARTER_ENV_FILE", "/dev/null");
    cmd
}

/// Run `command` to completion, failing the test rather than hanging forever if
/// it keeps running — a `serve` that wrongly started would otherwise never
/// return.
async fn run_until_exit(mut command: Command) -> Output {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn charter");

    let deadline = Instant::now() + CHILD_TIMEOUT;
    while child.try_wait().expect("poll charter").is_none() {
        assert!(Instant::now() < deadline, "charter never exited");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    child.wait_with_output().expect("collect charter output")
}

/// The port out of a `listening on http://HOST:PORT` log line.
fn listening_port(line: &str) -> Option<u16> {
    let address = line.split("listening on http://").nth(1)?;
    let address = address.split_whitespace().next()?;
    address.rsplit_once(':')?.1.parse().ok()
}

/// Start `command` (which must pass `--port 0`) and report the port it bound,
/// read out of its own startup log. Picking the port here instead would race
/// every other test for it between the probe closing the socket and the child
/// opening it.
///
/// Its stderr is drained on a thread, so a chatty child can't fill the pipe and
/// block, and so a failure can quote what it printed.
async fn spawn_serving(mut command: Command) -> (std::process::Child, u16, Arc<Mutex<String>>) {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn charter");

    let stderr = child.stderr.take().expect("stderr is piped");
    let log = Arc::new(Mutex::new(String::new()));
    let (found, port_rx) = std::sync::mpsc::channel();
    let sink = Arc::clone(&log);
    std::thread::spawn(move || {
        let mut found = Some(found);
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(port) = listening_port(&line)
                && let Some(sender) = found.take()
            {
                let _ = sender.send(port);
            }
            if let Ok(mut sink) = sink.lock() {
                sink.push_str(&line);
                sink.push('\n');
            }
        }
    });

    let deadline = Instant::now() + CHILD_TIMEOUT;
    let port = loop {
        if let Ok(port) = port_rx.try_recv() {
            break port;
        }
        if let Some(exited) = child.try_wait().expect("poll charter") {
            panic!("charter exited with {exited}; stderr: {}", stderr_of(&log));
        }
        assert!(
            Instant::now() < deadline,
            "charter never logged a listening port; stderr: {}",
            stderr_of(&log)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    (child, port, log)
}

fn stderr_of(log: &Arc<Mutex<String>>) -> String {
    log.lock().map_or_else(|_| String::new(), |log| log.clone())
}

/// Start `command` and return its first `/healthz` response, killing the child
/// before returning so a failed assertion can't leave a server running.
async fn healthz_of_child(command: Command) -> reqwest::Response {
    let (mut child, port, log) = spawn_serving(command).await;

    let healthz = format!("http://127.0.0.1:{port}/healthz");
    let client = reqwest::Client::new();
    let deadline = Instant::now() + CHILD_TIMEOUT;

    let response = loop {
        if let Some(exited) = child.try_wait().expect("poll charter") {
            panic!("charter exited with {exited}; stderr: {}", stderr_of(&log));
        }
        if let Ok(response) = client.get(&healthz).send().await {
            break response;
        }
        assert!(
            Instant::now() < deadline,
            "charter never started serving; stderr: {}",
            stderr_of(&log)
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };

    drop(child.kill());
    drop(child.wait());
    response
}

fn hsts_of(response: &reqwest::Response) -> Option<&str> {
    response
        .headers()
        .get("strict-transport-security")
        .and_then(|value| value.to_str().ok())
}

#[tokio::test]
async fn serve_refuses_to_start_on_a_public_bind_without_a_signing_key_when_app_env_is_unset() {
    let (_pool, url, _db) = postgres().await;

    let mut command = charter(&url);
    // The whole point: an operator who set neither, on an address the world can
    // reach, must not silently get the signing key published in this repo.
    // Port 0 so this never collides with another test's listener.
    command.args(["serve", "--host", "0.0.0.0", "--port", "0"]);

    let output = run_until_exit(command).await;
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "serve should have refused to start; stderr: {stderr}"
    );
    assert!(
        stderr.contains("COOKIE_SIGNING_KEY"),
        "stderr should name the variable to set: {stderr}"
    );
    assert!(
        stderr.contains("APP_ENV=development"),
        "stderr should offer the local-machine escape hatch: {stderr}"
    );
    // Configuration is validated before the bind is announced, so a refused
    // startup never prints a line an operator could read as "it came up".
    assert!(
        !stderr.contains("listening"),
        "a refused startup must not say it is listening: {stderr}"
    );
}

/// `APP_ENV=test` is no licence either: the harness always binds loopback, so a
/// public bind under a test label is the published key on a reachable port.
#[tokio::test]
async fn a_test_environment_on_a_public_bind_still_needs_a_signing_key() {
    let (_pool, url, _db) = postgres().await;

    let mut command = charter(&url);
    command
        .env("APP_ENV", "ci")
        .args(["serve", "--host", "0.0.0.0", "--port", "0"]);

    let output = run_until_exit(command).await;
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "serve should have refused to start; stderr: {stderr}"
    );
    assert!(
        stderr.contains("COOKIE_SIGNING_KEY"),
        "stderr should name the variable to set: {stderr}"
    );
    assert!(
        !stderr.contains("listening"),
        "a refused startup must not say it is listening: {stderr}"
    );
}

/// `charter dev` always uses the published development signing key, so on an
/// address other machines can reach it must refuse rather than hand anyone who
/// reads this repository the ability to forge a session cookie.
#[tokio::test]
async fn dev_refuses_a_public_bind_without_a_signing_key() {
    let (_pool, url, _db) = postgres().await;

    let mut command = charter(&url);
    command.args(["dev", "--host", "0.0.0.0", "--port", "0"]);

    let output = run_until_exit(command).await;
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "dev should have refused a public bind; stderr: {stderr}"
    );
    assert!(
        stderr.contains("COOKIE_SIGNING_KEY"),
        "stderr should name the variable to set: {stderr}"
    );
    assert!(
        !stderr.contains("listening"),
        "a refused startup must not say it is listening: {stderr}"
    );
}

/// The same bind with a key of its own is fine: what is refused is the built-in
/// key on a public address, not the address.
#[tokio::test]
async fn dev_starts_on_a_public_bind_once_a_signing_key_is_set() {
    let (_pool, url, _db) = postgres().await;

    let mut command = charter(&url);
    command
        .env("COOKIE_SIGNING_KEY", "s".repeat(OPERATOR_KEY_LEN))
        .args(["dev", "--host", "0.0.0.0", "--port", "0"]);

    let response = healthz_of_child(command).await;
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn dev_starts_on_loopback_without_a_signing_key() {
    let (_pool, url, _db) = postgres().await;

    // `charter dev` declares itself a development run, so on loopback it needs
    // no key even with APP_ENV unset.
    let mut command = charter(&url);
    command.args(["dev", "--host", "127.0.0.1", "--port", "0"]);

    let response = healthz_of_child(command).await;
    assert_eq!(response.status(), 200);
    assert!(
        hsts_of(&response).is_none(),
        "a development server must not pin the developer's browser to HTTPS"
    );
}

/// The other half of the signing-key policy: an operator who supplies a key is
/// served on a public address, `APP_ENV` or no `APP_ENV` — and gets `Secure`
/// cookies and HSTS along with it.
#[tokio::test]
async fn serve_starts_on_a_public_bind_with_a_signing_key_and_sets_hsts() {
    let (_pool, url, _db) = postgres().await;

    let mut command = charter(&url);
    command
        .env("COOKIE_SIGNING_KEY", "s".repeat(OPERATOR_KEY_LEN))
        .args(["serve", "--host", "0.0.0.0", "--port", "0"]);

    let response = healthz_of_child(command).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        hsts_of(&response),
        Some("max-age=31536000; includeSubDomains")
    );
}

/// `charter setup` writes a template saying `APP_ENV=development`, and that
/// template is routinely put behind TLS with a real key. The cookie can cross a
/// network there, so `Secure` and HSTS have to follow the bind, not the label.
#[tokio::test]
async fn a_public_bind_sets_hsts_even_when_app_env_says_development() {
    let (_pool, url, _db) = postgres().await;

    let mut command = charter(&url);
    command
        .env("APP_ENV", "development")
        .env("COOKIE_SIGNING_KEY", "s".repeat(OPERATOR_KEY_LEN))
        .args(["serve", "--host", "0.0.0.0", "--port", "0"]);

    let response = healthz_of_child(command).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        hsts_of(&response),
        Some("max-age=31536000; includeSubDomains"),
        "a development label on a public bind must not switch HSTS off"
    );
}

/// The built-in development key with `Secure` off, the shape a loopback
/// `charter dev` process runs with.
fn local_development_config() -> AuthConfig {
    AuthConfig {
        cookie_signing_key: vec![b'd'; OPERATOR_KEY_LEN],
        session_ttl: Duration::from_secs(7 * 24 * 60 * 60),
        cookie_secure: false,
        email_password_enabled: true,
        require_email_verification: false,
        default_role: "user".to_owned(),
        base_url: "http://localhost:3000".to_owned(),
        trusted_origins: Vec::new(),
        password_policy: server::PasswordPolicy::default(),
        providers: OAuthProviders::default(),
        trusted_proxies: Vec::new(),
    }
}

/// The panicking route is mounted on the real router, wrapped the way
/// `Server::run` wraps it, so the 500 comes from the deployed layer stack.
async fn panicking_handler() -> &'static str {
    panic!("a handler panicked on purpose");
}

#[tokio::test]
async fn a_panicking_handler_returns_500_and_the_server_keeps_serving() {
    let (pool, _url, _db) = postgres().await;
    let state = server::AppState::with_auth_config(pool, local_development_config());
    let app = server::harden(
        server::router(state).route("/boom", get(panicking_handler)),
        &[],
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    let _server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("axum::serve");
    });

    let client = reqwest::Client::new();
    let response = client
        .get(format!("http://{address}/boom"))
        .send()
        .await
        .expect("panicking route answers");

    assert_eq!(response.status(), 500);
    assert_eq!(
        response.headers()["content-type"]
            .to_str()
            .expect("content-type"),
        "application/vnd.api+json"
    );
    let body: Value = response.json().await.expect("json:api error document");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("internal_error"));

    let after = client
        .get(format!("http://{address}/healthz"))
        .send()
        .await
        .expect("server still listening after the panic");
    assert_eq!(after.status(), 200);
}

/// A `charter` invocation with no `DATABASE_URL` and no inherited `.env`, so
/// the SQLite default is the only possible target.
fn charter_without_database_url() -> Command {
    let mut cmd = Command::new(charter_binary());
    cmd.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd.env("CHARTER_ENV_FILE", "/dev/null");
    cmd.env_remove("DATABASE_URL");
    cmd
}

#[tokio::test]
async fn health_without_database_url_reports_the_sqlite_default() {
    let mut command = charter_without_database_url();
    command.arg("health");

    let output = run_until_exit(command).await;
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "health should not require DATABASE_URL:\n{stderr}"
    );
    assert!(
        stderr.contains("database: ./charter.db"),
        "expected the SQLite default label, got:\n{stderr}"
    );
    assert!(
        !stderr.contains("DATABASE_URL is not set"),
        "must not fail with config.missing_env:\n{stderr}"
    );
}

#[tokio::test]
async fn migrate_without_database_url_creates_the_sqlite_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut command = charter_without_database_url();
    command.current_dir(dir.path()).arg("migrate");

    let output = run_until_exit(command).await;
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "migrate should not require DATABASE_URL:\n{stderr}"
    );
    assert!(
        !stderr.contains("DATABASE_URL is not set"),
        "must not fail with config.missing_env:\n{stderr}"
    );
    assert!(
        dir.path().join("charter.db").exists(),
        "expected sqlite:./charter.db to be created in {}",
        dir.path().display()
    );
}
