use std::fs;
use std::path::Path;

/// The file loaded when `--env-file` is absent.
const DEFAULT_ENV_FILE: &str = ".env";

/// Apply the env-file policy for one command invocation. An explicit
/// `--env-file` must exist (typo is an error); the implicit `./.env` is
/// best-effort (absent is fine, malformed still fails). No walk up to parent
/// directories.
pub(crate) fn init(explicit: Option<&Path>) -> Result<(), cli::CliError> {
    init_from(Path::new("."), explicit)
}

/// `init` with the implicit-`.env` search directory made explicit, so tests
/// don't have to move the process working directory.
fn init_from(dir: &Path, explicit: Option<&Path>) -> Result<(), cli::CliError> {
    if let Some(path) = explicit {
        return load(path);
    }

    let default = dir.join(DEFAULT_ENV_FILE);
    if default.is_file() {
        load(&default)
    } else {
        Ok(())
    }
}

/// Load environment variables from a `.env` file into the process
/// environment. Variables already present in the real environment are left
/// untouched (shell wins over file). A line with an empty value (`KEY=`) is
/// skipped rather than setting an empty string, so "empty" and "unset" are
/// the same thing.
pub(crate) fn load(path: &Path) -> Result<(), cli::CliError> {
    let contents = fs::read_to_string(path).map_err(|e| {
        cli::CliError::new(
            cli::Code::ConfigEnvFileUnreadable,
            format!("could not read the env file {}", path.display()),
        )
        .with_detail(e.to_string())
        .with_step("Check the path — `--env-file` must name a file that exists.")
        .with_step("Drop `--env-file` to fall back to `./.env`, which is optional.")
    })?;
    for (i, raw) in contents.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let rest = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = rest.split_once('=') else {
            return Err(malformed(path, i + 1, "expected KEY=VALUE"));
        };
        let key = key.trim();
        let value = unquote(value.trim());
        if key.is_empty() {
            return Err(malformed(path, i + 1, "empty key"));
        }
        // Empty means unset, not "set to the empty string": `.env.example`
        // ships bare `KEY=` placeholders, and setting them would turn a
        // typed flag like `--port` into a parse failure instead of a clean
        // "not set".
        if value.is_empty() {
            continue;
        }
        if std::env::var_os(key).is_none() {
            // SAFETY: env mutation happens once per command, before any
            // concurrent task reads from the environment.
            #[allow(unsafe_code)]
            unsafe {
                std::env::set_var(key, value);
            };
        }
    }
    Ok(())
}

/// One badly formed env-file line, located so the operator can go fix it.
fn malformed(path: &Path, line: usize, problem: &str) -> cli::CliError {
    cli::CliError::new(
        cli::Code::ConfigEnvFileMalformed,
        format!("{}:{line}: {problem}", path.display()),
    )
    .with_step("Each line must be `KEY=VALUE`; blank lines and `#` comments are ignored.")
}

fn strip_comment(line: &str) -> &str {
    // Only treat `#` as a comment if it is not inside a quoted value. Cheap
    // pass: if the first non-whitespace char is `#`, it's a full-line comment.
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') { "" } else { line }
}

fn unquote(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            // SAFETY of slicing: the first and last bytes are ASCII quote chars,
            // so indices 1 and value.len() - 1 are guaranteed UTF-8 boundaries.
            #[expect(clippy::string_slice)] // bounds are ASCII-anchored above
            return &value[1..value.len() - 1];
        }
    }
    value
}

#[cfg(test)]
mod tests {
    #![expect(clippy::unwrap_used)]

    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A scratch directory unique to one test, removed on drop (tests run
    /// concurrently, so each needs its own directory rather than moving the
    /// shared working directory).
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "charter-env-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, name: &str, contents: &str) -> std::path::PathBuf {
            let path = self.0.join(name);
            fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    fn read(key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    #[test]
    fn explicit_file_is_loaded() {
        let scratch = Scratch::new();
        let path = scratch.write("custom.env", "CHARTER_TEST_EXPLICIT=yes\n");

        init(Some(&path)).unwrap();

        assert_eq!(read("CHARTER_TEST_EXPLICIT").as_deref(), Some("yes"));
    }

    #[test]
    fn explicit_file_must_exist() {
        let scratch = Scratch::new();
        let missing = scratch.0.join("nope.env");

        let err = init(Some(&missing)).unwrap_err();

        assert_eq!(err.code(), cli::Code::ConfigEnvFileUnreadable);
        assert!(
            err.summary().starts_with("could not read the env file "),
            "{err}"
        );
    }

    #[test]
    fn default_file_is_loaded_when_present() {
        let scratch = Scratch::new();
        scratch.write(DEFAULT_ENV_FILE, "CHARTER_TEST_DEFAULT=from-dotenv\n");

        init_from(&scratch.0, None).unwrap();

        assert_eq!(read("CHARTER_TEST_DEFAULT").as_deref(), Some("from-dotenv"));
    }

    #[test]
    fn missing_default_file_is_not_an_error() {
        let scratch = Scratch::new();

        assert!(init_from(&scratch.0, None).is_ok());
    }

    #[test]
    fn real_environment_wins_over_the_file() {
        let scratch = Scratch::new();
        scratch.write(DEFAULT_ENV_FILE, "CHARTER_TEST_PRECEDENCE=from-file\n");

        // `load` only sets a key that isn't already present (see its doc
        // comment), so loading it once here stands in for "already in the
        // shell environment" without a second, unaudited env mutation.
        let shell = scratch.write("shell.env", "CHARTER_TEST_PRECEDENCE=from-shell\n");
        load(&shell).unwrap();

        init_from(&scratch.0, None).unwrap();

        assert_eq!(
            read("CHARTER_TEST_PRECEDENCE").as_deref(),
            Some("from-shell")
        );
    }

    #[test]
    fn malformed_default_file_still_fails() {
        let scratch = Scratch::new();
        scratch.write(DEFAULT_ENV_FILE, "not a key value pair\n");

        let err = init_from(&scratch.0, None).unwrap_err();

        assert_eq!(err.code(), cli::Code::ConfigEnvFileMalformed);
        assert!(err.summary().ends_with(":1: expected KEY=VALUE"), "{err}");
    }

    #[test]
    fn empty_value_leaves_the_variable_unset() {
        let scratch = Scratch::new();
        let path = scratch.write(
            "empty.env",
            "CHARTER_TEST_EMPTY=\nCHARTER_TEST_AFTER_EMPTY=set\n",
        );

        init(Some(&path)).unwrap();

        assert_eq!(read("CHARTER_TEST_EMPTY"), None);
        // The rest of the file still loads.
        assert_eq!(read("CHARTER_TEST_AFTER_EMPTY").as_deref(), Some("set"));
    }

    #[test]
    fn comments_and_quotes_are_stripped() {
        let scratch = Scratch::new();
        let path = scratch.write(
            "quoted.env",
            "# leading comment\n\nexport CHARTER_TEST_QUOTED=\"a b\"\n",
        );

        init(Some(&path)).unwrap();

        assert_eq!(read("CHARTER_TEST_QUOTED").as_deref(), Some("a b"));
    }
}
