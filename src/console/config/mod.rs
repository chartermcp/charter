//! Console commands for importing and exporting the TOML config file.

use std::path::PathBuf;

mod document;
pub mod export;
pub mod import;
mod sync;
mod validate;

const DEFAULT_PATH: &str = "charter.toml";

/// Pick the config path: `--path`, then the environment variable, then `charter.toml`. YAML paths are refused.
fn resolve_path(path: Option<String>, env_var: &str) -> laravel::Result<PathBuf> {
    let path = path
        .or_else(|| std::env::var(env_var).ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| DEFAULT_PATH.to_string());
    let path = PathBuf::from(path);

    let is_yaml = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml"));

    if is_yaml {
        return Err(laravel::Error::msg(format!(
            "{} is not supported. The config file is TOML",
            path.display()
        )));
    }

    Ok(path)
}
