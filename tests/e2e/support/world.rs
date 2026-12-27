//! One isolated Charter process tree: temp cwd, fresh database, CLI/HTTP/MCP clients.

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use tempfile::TempDir;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::time::sleep;

use super::cli::{self, Cli, CliOutput};
use super::database::Database;
use super::mcp::{McpHttp, McpStdio};

/// Default fixture imported by HTTP and MCP tests.
pub const FIXTURE: &str = "charter.toml";

/// Isolated Charter under test. Dropping it kills children and drops the database.
#[derive(Debug)]
pub struct World {
    db: Database,
    workdir: TempDir,
    app_key: String,
    port: u16,
    origin: String,
    env: Vec<(OsString, OsString)>,
    http: reqwest::Client,
    serve: Mutex<Option<Child>>,
    mcp: Mutex<Option<Child>>,
}

impl World {
    /// Empty database. The first CLI command or `serve` auto-migrates.
    ///
    /// # Panics
    ///
    /// Panics when Postgres cannot create the database, the temp cwd cannot be
    /// created, or the HTTP client cannot be built.
    pub async fn fresh() -> Self {
        let db = Database::create().await;
        let workdir = TempDir::new().expect("temp workdir");
        let port = free_port();
        let origin = format!("http://127.0.0.1:{port}");
        let app_key = generate_app_key();
        let env = child_env(&db.url, &app_key, port, &origin);
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("http client");

        Self {
            db,
            workdir,
            app_key,
            port,
            origin,
            env,
            http,
            serve: Mutex::new(None),
            mcp: Mutex::new(None),
        }
    }

    /// `http://127.0.0.1:<port>` for this world.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// TCP port reserved for `serve`.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Temporary working directory used as the child process cwd.
    #[must_use]
    pub fn workdir(&self) -> &Path {
        self.workdir.path()
    }

    /// Postgres URL of this world's database.
    #[must_use]
    pub fn database_url(&self) -> &str {
        &self.db.url
    }

    /// `APP_KEY` injected into child processes.
    #[must_use]
    pub fn app_key(&self) -> &str {
        &self.app_key
    }

    /// Spawn `charter` with `args`, capturing status, stdout, and stderr.
    ///
    /// # Panics
    ///
    /// Panics when the process cannot be spawned or exceeds the CLI timeout.
    pub async fn cli(&self, args: impl IntoIterator<Item = impl AsRef<str>>) -> CliOutput {
        self.cli_with(Cli::new(args)).await
    }

    /// Spawn `charter` with JSON, `-n`, and optional PTY stdin for prompts.
    ///
    /// # Panics
    ///
    /// Panics when the process cannot be spawned or exceeds the CLI timeout.
    pub async fn cli_with(&self, request: Cli) -> CliOutput {
        cli::run(self.workdir.path(), &self.env, request).await
    }

    /// Apply a fixture from `tests/e2e/fixtures/` or an explicit path.
    ///
    /// # Panics
    ///
    /// Panics when the fixture path is not UTF-8 or the import command fails to run.
    pub async fn import(&self, fixture: impl AsRef<Path>) -> CliOutput {
        let path = resolve_fixture(fixture.as_ref()).await;
        self.cli([
            "config:import",
            "--path",
            path.to_str().expect("fixture path is utf-8"),
            "--apply",
        ])
        .await
    }

    /// Start `charter serve` and wait until `GET /up` succeeds.
    ///
    /// # Panics
    ///
    /// Panics when `serve` cannot be spawned, exits before becoming healthy, or
    /// `GET /up` does not succeed within 30s.
    pub async fn serve(&self) {
        self.spawn_serve(&[]).await;
        self.wait_until_up(&self.http, &format!("{}/up", self.origin)).await;
    }

    /// Start `charter serve` with extra environment variables, without waiting for `/up`.
    ///
    /// # Panics
    ///
    /// Panics when `serve` cannot be spawned.
    pub async fn spawn_serve(&self, extra_env: &[(&str, &str)]) {
        {
            let serve = self.serve.lock().expect("serve lock");
            if serve.is_some() {
                return;
            }
        }

        let mut command = self.command();
        for (key, value) in extra_env {
            command.env(key, value);
        }

        let mut child = command
            .arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn charter serve");

        if let Some(mut stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                // INTENTIONAL: drain the pipe so `serve` cannot block on a full buffer.
                let _ = stderr.read_to_end(&mut buf).await;
            });
        }
        if let Some(mut stdout) = child.stdout.take() {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                // INTENTIONAL: drain the pipe so `serve` cannot block on a full buffer.
                let _ = stdout.read_to_end(&mut buf).await;
            });
        }

        *self.serve.lock().expect("serve lock") = Some(child);
    }

    /// Wait until `GET url` succeeds with `client`, or panic after 30s.
    ///
    /// # Panics
    ///
    /// Panics when `serve` exits before becoming healthy, or the URL does not succeed within 30s.
    pub async fn wait_until_up(&self, client: &reqwest::Client, url: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);

        loop {
            if let Some(status) = self.serve_exited() {
                panic!("charter serve exited {status} before GET {url} succeeded");
            }

            if let Ok(response) = client.get(url).send().await
                && response.status().is_success()
            {
                return;
            }

            if tokio::time::Instant::now() >= deadline {
                panic!("GET {url} did not succeed within 30s");
            }

            sleep(Duration::from_millis(50)).await;
        }
    }

    /// Reqwest client bound to this world's origin. Call [`Self::serve`] first.
    #[must_use]
    pub fn http(&self) -> Http<'_> {
        Http {
            client: &self.http,
            origin: &self.origin,
        }
    }

    /// Spawn `charter mcp:stdio` and connect an rmcp client to its pipes.
    ///
    /// # Panics
    ///
    /// Panics when the process cannot be spawned or the MCP handshake exceeds 15s.
    pub async fn mcp_stdio(&self) -> McpStdio {
        self.stop_mcp();

        let mut child = self
            .command()
            .arg("mcp:stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn charter mcp:stdio");

        let stdin = child.stdin.take().expect("mcp stdin");
        let stdout = child.stdout.take().expect("mcp stdout");
        if let Some(mut stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                // INTENTIONAL: drain stderr so MCP stdio cannot block on a full buffer.
                let _ = stderr.read_to_end(&mut buf).await;
            });
        }

        *self.mcp.lock().expect("mcp lock") = Some(child);
        tokio::time::timeout(Duration::from_secs(15), McpStdio::connect(stdout, stdin))
            .await
            .expect("mcp stdio client connects within 15s")
    }

    /// JSON-RPC client for `POST /mcp` with `Authorization: Bearer <token>`.
    #[must_use]
    pub fn mcp_http(&self, token: &str) -> McpHttp {
        McpHttp::new(self.http.clone(), self.origin.clone(), Some(token.to_string()))
    }

    /// JSON-RPC client for `POST /mcp` with no Authorization header.
    #[must_use]
    pub fn mcp_http_anonymous(&self) -> McpHttp {
        McpHttp::new(self.http.clone(), self.origin.clone(), None)
    }

    /// Create a password user through `users:create`, then assign `roles`.
    ///
    /// Password, confirmation, the roles prompt, and the final confirm are answered on a PTY.
    /// Roles must already exist (import the fixture or create them first). Assignment uses
    /// `roles:assign` so the helper does not have to drive the multiselect widget.
    ///
    /// # Panics
    ///
    /// Panics when user creation or role assignment fails.
    pub async fn create_user(&self, name: &str, email: &str, password: &str, roles: &[&str]) -> CliOutput {
        let roles_listed = self.cli(["roles:list"]).await;
        let mut stdin = format!("{password}\n{password}\n");
        if roles_listed.stdout.contains("No roles found") || roles_listed.stderr.contains("No roles found") {
            stdin.push_str("n\n");
        } else {
            stdin.push('\n');
        }
        stdin.push_str("y\n");

        let created = self
            .cli_with(Cli::new(["users:create", name, email]).stdin(stdin))
            .await;
        created.assert_success();

        if !roles.is_empty() {
            let users = self.cli(["users:list"]).await;
            users.assert_success();
            let user_id = cli::id_from_list(&users.stdout, email);
            let role_list = self.cli(["roles:list"]).await;
            role_list.assert_success();
            for role in roles {
                let role_id = cli::id_from_list(&role_list.stdout, role);
                self.cli(["roles:assign", &role_id, &user_id]).await.assert_success();
            }
        }

        created
    }

    /// Issue an access token with `tokens:create`. The token is the last stdout line.
    ///
    /// # Panics
    ///
    /// Panics when `tokens:create` fails or prints no token.
    pub async fn issue_token(&self, email: &str) -> String {
        let output = self.cli(["tokens:create", email, "e2e"]).await;
        output.assert_success();
        output
            .stdout
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_else(|| panic!("tokens:create printed no token:\n{}", output.stdout))
            .trim()
            .to_string()
    }

    fn command(&self) -> Command {
        let mut command = Command::new(cli::binary());
        command.current_dir(self.workdir.path()).env_clear();
        for (key, value) in &self.env {
            command.env(key, value);
        }
        command
    }

    fn serve_exited(&self) -> Option<i32> {
        let mut serve = self.serve.lock().expect("serve lock");
        let child = serve.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(1)),
            _ => None,
        }
    }

    fn stop_mcp(&self) {
        if let Some(mut child) = self.mcp.lock().expect("mcp lock").take() {
            // INTENTIONAL: replacing the stdio client; a kill error is not actionable.
            let _ = child.start_kill();
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(child) = self.serve.lock().expect("serve lock").take() {
            kill_child(child);
        }
        if let Some(child) = self.mcp.lock().expect("mcp lock").take() {
            kill_child(child);
        }
        self.db.drop_blocking();
    }
}

/// Thin reqwest wrapper that prefixes this world's origin.
#[derive(Debug)]
pub struct Http<'a> {
    client: &'a reqwest::Client,
    origin: &'a str,
}

impl Http<'_> {
    /// Absolute URL for `path` on this world's origin.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else if path.starts_with('/') {
            format!("{}{path}", self.origin)
        } else {
            format!("{}/{path}", self.origin)
        }
    }

    /// Start a GET request for `path`.
    pub fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.get(self.url(path))
    }

    /// Start a POST request for `path`.
    pub fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.post(self.url(path))
    }

    /// Start a PUT request for `path`.
    pub fn put(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.put(self.url(path))
    }

    /// Start a PATCH request for `path`.
    pub fn patch(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.patch(self.url(path))
    }

    /// Start a DELETE request for `path`.
    pub fn delete(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.delete(self.url(path))
    }

    /// Underlying reqwest client.
    pub fn client(&self) -> &reqwest::Client {
        self.client
    }
}

/// Resolve a fixture name or path to an absolute TOML file.
#[must_use]
pub fn fixture_path(fixture: &Path) -> PathBuf {
    if fixture.is_absolute() {
        return fixture.to_path_buf();
    }

    let named = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/e2e/fixtures")
        .join(fixture);
    if named.exists() {
        return named;
    }

    fixture.to_path_buf()
}

async fn resolve_fixture(fixture: &Path) -> PathBuf {
    if fixture.is_absolute() {
        return fixture.to_path_buf();
    }

    let named = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/e2e/fixtures")
        .join(fixture);
    // INTENTIONAL: a missing or unreadable fixture falls through to the given path.
    if tokio::fs::try_exists(&named).await.unwrap_or(false) {
        return named;
    }

    fixture.to_path_buf()
}

fn child_env(database_url: &str, app_key: &str, port: u16, origin: &str) -> Vec<(OsString, OsString)> {
    let mut env = Vec::new();
    for key in [
        "PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "TMP", "TEMP", "TZ",
    ] {
        if let Ok(value) = std::env::var(key) {
            env.push((OsString::from(key), OsString::from(value)));
        }
    }

    let port = port.to_string();
    let pairs = [
        ("APP_ENV", "local"),
        ("APP_KEY", app_key),
        ("APP_DEBUG", "false"),
        ("APP_URL", origin),
        ("DATABASE_URL", database_url),
        ("DB_CONNECTION", "postgres"),
        ("CHARTER_AUTO_MIGRATE", "true"),
        ("CHARTER_ALLOW_SIGNUP", "false"),
        ("CHARTER_AUTH_MODE", "password"),
        ("CHARTER_LICENSE", ""),
        ("QUEUE_CONNECTION", "sync"),
        ("CACHE_STORE", "database"),
        ("SESSION_DRIVER", "database"),
        ("OTEL_SDK_DISABLED", "true"),
        ("SERVER_HOST", "127.0.0.1"),
        ("SERVER_PORT", port.as_str()),
        ("BCRYPT_ROUNDS", "4"),
        ("LOG_LEVEL", "error"),
        ("LOG_CHANNEL", "stderr"),
        ("MAIL_MAILER", "log"),
        ("INERTIA_SSR", "false"),
        ("BROADCAST_CONNECTION", "log"),
        ("FILESYSTEM_DISK", "local"),
        ("TERM", "xterm"),
    ];

    for (key, value) in pairs {
        env.push((OsString::from(key), OsString::from(value)));
    }

    env
}

fn generate_app_key() -> String {
    let mut key = [0_u8; 32];
    getrandom::fill(&mut key).expect("os random bytes for APP_KEY");
    format!("base64:{}", base64::engine::general_purpose::STANDARD.encode(key))
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind free port")
        .local_addr()
        .expect("free port addr")
        .port()
}

fn kill_child(mut child: Child) {
    // INTENTIONAL: Drop cannot recover from a kill failure; wait briefly, then continue.
    let _ = child.start_kill();
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return,
        }
    }
}
