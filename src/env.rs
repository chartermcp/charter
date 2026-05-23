use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use crate::CliError;

/// Optionally load environment variables from a .env file, then verify that
/// every name in `required` is present in the process environment.
///
/// Resolution order:
///   1. If `explicit` is `Some`, that file is loaded with no prompt.
///   2. Otherwise, if `.env` is present in the cwd: load it without asking
///      when `allow_read` is true, else prompt for consent (Deno-style).
///   3. Otherwise, only the inherited process env is used.
pub(crate) fn ensure(
    explicit: Option<&Path>,
    allow_read: bool,
    required: &[&str],
) -> Result<(), CliError> {
    if let Some(path) = explicit {
        apply(path)?;
    } else {
        let default = PathBuf::from(".env");
        if default.exists() {
            let approved = allow_read || prompt_consent(&default)?;
            if approved {
                apply(&default)?;
            }
        }
    }
    require(required)
}

fn prompt_consent(path: &Path) -> io::Result<bool> {
    println!("⚠ snaapi detected {} in this directory.", path.display());
    println!("  Read it and load its variables into the environment for this run?");
    print!("  Allow? [y/N] ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let answer = line.trim().to_lowercase();
    Ok(answer == "y" || answer == "yes")
}

fn apply(path: &Path) -> Result<(), CliError> {
    let contents =
        fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let mut loaded = 0usize;
    for (i, raw) in contents.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let rest = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = rest.split_once('=') else {
            return Err(format!("{}:{}: expected KEY=VALUE", path.display(), i + 1).into());
        };
        let key = key.trim();
        let value = unquote(value.trim());
        if key.is_empty() {
            return Err(format!("{}:{}: empty key", path.display(), i + 1).into());
        }
        if std::env::var_os(key).is_none() {
            // SAFETY: env mutation happens once per command, before any
            // concurrent task reads from the environment.
            #[allow(unsafe_code)]
            unsafe {
                std::env::set_var(key, value);
            };
            loaded += 1;
        }
    }
    println!("Loaded {loaded} variable(s) from {}", path.display());
    Ok(())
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
            #[allow(clippy::string_slice)] // bounds are ASCII-anchored above
            return &value[1..value.len() - 1];
        }
    }
    value
}

fn require(vars: &[&str]) -> Result<(), CliError> {
    let missing: Vec<&str> = vars
        .iter()
        .copied()
        .filter(|v| std::env::var(v).is_err())
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let list = missing.join(", ");
    Err(format!(
        "missing required environment variable(s): {list}\n  \
         Set them in your shell or supply a .env file (pass --env-file <path> \
         or place a .env in the current directory and approve the prompt)."
    )
    .into())
}
