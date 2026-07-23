use std::fs;
use std::path::Path;

/// Load environment variables from a `.env` file into the process environment.
///
/// Callers opt in by passing `--env-file <path>`; there is no auto-detection of
/// `.env` in the current directory. Variables already present in the real
/// environment are left untouched, so the shell always wins over the file.
pub(crate) fn load(path: &Path) -> Result<(), String> {
    let contents =
        fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    for (i, raw) in contents.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let rest = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = rest.split_once('=') else {
            return Err(format!("{}:{}: expected KEY=VALUE", path.display(), i + 1));
        };
        let key = key.trim();
        let value = unquote(value.trim());
        if key.is_empty() {
            return Err(format!("{}:{}: empty key", path.display(), i + 1));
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
