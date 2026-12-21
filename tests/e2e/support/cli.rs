//! Spawn the `charter` binary and capture status, stdout, and stderr.

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

const CLI_TIMEOUT: Duration = Duration::from_secs(30);

/// Arguments and optional stdin for one `charter` invocation.
#[derive(Clone, Debug, Default)]
pub struct Cli {
    /// Command name and arguments, without the binary path.
    pub args: Vec<String>,
    /// Prompt answers written to a PTY. `None` runs with pipes and no stdin.
    pub stdin: Option<String>,
    /// Pass `--json` so CLI errors are structured on stderr.
    pub json: bool,
    /// Pass `-n` / `--no-interaction`.
    pub no_interaction: bool,
}

impl Cli {
    /// Build a request from command arguments.
    #[must_use]
    pub fn new(args: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        Self {
            args: args.into_iter().map(|arg| arg.as_ref().to_string()).collect(),
            stdin: None,
            json: false,
            no_interaction: false,
        }
    }

    /// Answer interactive prompts on a PTY.
    #[must_use]
    pub fn stdin(mut self, stdin: impl Into<String>) -> Self {
        self.stdin = Some(stdin.into());
        self
    }

    /// Request JSON error output.
    #[must_use]
    pub fn json(mut self) -> Self {
        self.json = true;
        self
    }

    /// Disable interactive prompts.
    #[must_use]
    pub fn no_interaction(mut self) -> Self {
        self.no_interaction = true;
        self
    }
}

/// Captured result of one `charter` process.
#[derive(Clone, Debug)]
pub struct CliOutput {
    /// Process exit code. `1` when the process was killed by a signal.
    pub status: i32,
    /// Captured stdout.
    pub stdout: String,
    /// Captured stderr. For PTY runs this is the prompt transcript.
    pub stderr: String,
}

impl CliOutput {
    /// Whether the process exited 0.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.status == 0
    }

    /// Panic with stdout and stderr unless the process exited 0.
    ///
    /// # Panics
    ///
    /// Panics when the process did not exit 0.
    pub fn assert_success(&self) -> &Self {
        assert!(
            self.is_success(),
            "charter exited {}: stdout:\n{}\nstderr:\n{}",
            self.status,
            self.stdout,
            self.stderr
        );
        self
    }

    /// Parse stdout as JSON.
    ///
    /// # Panics
    ///
    /// Panics when stdout is not JSON.
    pub fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim()).unwrap_or_else(|error| {
            panic!(
                "stdout is not JSON ({error}): {}\nstderr:\n{}",
                self.stdout, self.stderr
            )
        })
    }

    /// Parse stderr as JSON.
    ///
    /// # Panics
    ///
    /// Panics when stderr is not JSON.
    pub fn error_json(&self) -> Value {
        serde_json::from_str(self.stderr.trim()).unwrap_or_else(|error| {
            panic!(
                "stderr is not JSON ({error}): {}\nstdout:\n{}",
                self.stderr, self.stdout
            )
        })
    }
}

pub(super) fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_charter")
}

pub(super) async fn run(workdir: &Path, env: &[(OsString, OsString)], request: Cli) -> CliOutput {
    let workdir = workdir.to_path_buf();
    let env = env.to_vec();
    tokio::task::spawn_blocking(move || run_blocking(&workdir, &env, request))
        .await
        .expect("cli thread")
}

fn run_blocking(workdir: &Path, env: &[(OsString, OsString)], request: Cli) -> CliOutput {
    let mut args = request.args;
    if request.json && !args.iter().any(|arg| arg == "--json") {
        args.push(String::from("--json"));
    }
    if request.no_interaction && !args.iter().any(|arg| arg == "-n" || arg == "--no-interaction") {
        args.push(String::from("-n"));
    }

    if let Some(stdin) = request.stdin {
        run_with_pty(workdir, env, &args, &stdin)
    } else {
        run_with_pipes(workdir, env, &args)
    }
}

fn run_with_pipes(workdir: &Path, env: &[(OsString, OsString)], args: &[String]) -> CliOutput {
    let mut command = base_command(workdir, env, args);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = command.spawn().expect("spawn charter");
    drop(command);
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("wait charter") {
            let mut stdout = String::new();
            let mut stderr = String::new();
            if let Some(mut out) = child.stdout.take() {
                // INTENTIONAL: a closed pipe still leaves whatever was captured.
                let _ = out.read_to_string(&mut stdout);
            }
            if let Some(mut err) = child.stderr.take() {
                // INTENTIONAL: a closed pipe still leaves whatever was captured.
                let _ = err.read_to_string(&mut stderr);
            }
            return CliOutput {
                status: status.code().unwrap_or(1),
                stdout,
                stderr,
            };
        }
        if started.elapsed() > CLI_TIMEOUT {
            // INTENTIONAL: timeout already failed the test; kill errors are not actionable.
            let _ = child.kill();
            let _ = child.wait();
            panic!("charter {} timed out after {}s", args.join(" "), CLI_TIMEOUT.as_secs());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn run_with_pty(workdir: &Path, env: &[(OsString, OsString)], args: &[String], stdin: &str) -> CliOutput {
    let (master, slave) = open_pty();
    let slave_in = slave.try_clone().expect("clone pty slave");
    let slave_err = slave.try_clone().expect("clone pty slave");

    let mut command = base_command(workdir, env, args);
    command
        .stdin(Stdio::from(slave_in))
        .stdout(Stdio::piped())
        .stderr(Stdio::from(slave_err));
    drop(slave);

    let mut child = command.spawn().expect("spawn charter");
    // Command still owns the slave ends until dropped; leaving them open keeps the PTY master from seeing EOF...
    drop(command);

    let mut master_file = File::from(master);

    let mut master_reader = master_file.try_clone().expect("clone pty master");
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        // INTENTIONAL: PTY EOF or a read error both end the transcript.
        let _ = master_reader.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    master_file.write_all(stdin.as_bytes()).expect("write pty stdin");
    master_file.flush().expect("flush pty stdin");

    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait charter") {
            break status;
        }
        if started.elapsed() > CLI_TIMEOUT {
            // INTENTIONAL: timeout already failed the test; kill and join errors are not actionable.
            let _ = child.kill();
            let _ = child.wait();
            drop(master_file);
            let _ = reader.join();
            panic!(
                "charter {} timed out after {}s waiting for prompts",
                args.join(" "),
                CLI_TIMEOUT.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    drop(master_file);
    let stderr = reader.join().unwrap_or_default();
    let mut stdout = String::new();
    if let Some(mut out) = child.stdout.take() {
        // INTENTIONAL: a closed pipe still leaves whatever was captured.
        let _ = out.read_to_string(&mut stdout);
    }

    CliOutput {
        status: status.code().unwrap_or(1),
        stdout,
        stderr,
    }
}

fn base_command(workdir: &Path, env: &[(OsString, OsString)], args: &[String]) -> Command {
    let mut command = Command::new(binary());
    command
        .current_dir(workdir)
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(key, value)| (key, value)));
    command
}

fn open_pty() -> (OwnedFd, OwnedFd) {
    let mut master = 0;
    let mut slave = 0;
    // SAFETY: openpty writes two owned fds on success; null name/termios/winsize are allowed.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(rc, 0, "openpty failed: {}", std::io::Error::last_os_error());

    // SAFETY: openpty returned success, so both fds are open and owned by this process.
    unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) }
}

/// Find a UUID on a CLI table row that also contains `needle`.
///
/// # Panics
///
/// Panics when no matching row contains a UUID.
pub(super) fn id_from_list(output: &str, needle: &str) -> String {
    for line in output.lines() {
        if !line.contains(needle) {
            continue;
        }
        if let Some(id) = uuid_in(line) {
            return id;
        }
    }
    panic!("no id for `{needle}` in:\n{output}");
}

fn uuid_in(line: &str) -> Option<String> {
    line.split_whitespace().find_map(|token| {
        let token = token.trim_matches(|c: char| !c.is_ascii_hexdigit() && c != '-');
        if token.len() == 36 && token.chars().filter(|c| *c == '-').count() == 4 {
            Some(token.to_string())
        } else {
            None
        }
    })
}
