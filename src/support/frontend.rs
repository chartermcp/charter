//! Embed the HTML views and public assets so a shipped binary can render pages from any cwd.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use laravel::config::{Config, Env};
use sha2::{Digest, Sha256};

include!(concat!(env!("OUT_DIR"), "/frontend_embed.rs"));

/// Point `base_path` at extracted views and assets when the process cwd has none.
///
/// laravel-rust reads `resources/views` and `public` from the base path at runtime, so a
/// shipped binary started outside the source tree would otherwise 500 on HTML routes.
pub(crate) fn attach(config: &mut Config, env: &Env) {
    let original = resolved_base(&config.app.base_path);
    if has_views(&original) || explicit_base_path(env) {
        return;
    }

    match extract_runtime_root(&original) {
        Ok(root) => config.app.base_path = root,
        Err(error) => {
            eprintln!("charter couldn't unpack the web UI: {error}");
        }
    }
}

fn explicit_base_path(env: &Env) -> bool {
    env.get::<String>("APP_BASE_PATH")
        .is_some_and(|value| !value.is_empty() && value != ".")
}

fn has_views(base: &Path) -> bool {
    base.join("resources/views/app.html").is_file()
}

fn resolved_base(base: &Path) -> PathBuf {
    if base.is_absolute() {
        return base.to_path_buf();
    }

    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(base)
}

fn extract_runtime_root(original: &Path) -> io::Result<PathBuf> {
    let fingerprint_dir = cache_dir().join("charter").join("frontend").join(content_fingerprint());
    let payload = fingerprint_dir.join("payload");
    ensure_payload(&payload)?;

    let root = fingerprint_dir.join("roots").join(cwd_key(original));
    ensure_overlay(&root, original)?;
    Ok(root)
}

fn ensure_payload(payload: &Path) -> io::Result<()> {
    if has_views(payload) && payload.join("public").is_dir() {
        return Ok(());
    }

    let tmp = sibling_tmp(payload);
    // INTENTIONAL: a leftover temp dir from a crashed unpack should not block this boot.
    let _ = fs::remove_dir_all(&tmp);
    write_tree(&tmp, "resources/views", EMBEDDED_VIEWS)?;
    write_tree(&tmp, "public", EMBEDDED_PUBLIC)?;

    if let Some(parent) = payload.parent() {
        fs::create_dir_all(parent)?;
    }

    match fs::rename(&tmp, payload) {
        Ok(()) => Ok(()),
        Err(_error) if has_views(payload) => {
            // INTENTIONAL: another process finished the same unpack first.
            let _ = fs::remove_dir_all(&tmp);
            Ok(())
        }
        Err(error) => {
            // INTENTIONAL: the unpack already failed; leftover temp files are not the reported error.
            let _ = fs::remove_dir_all(&tmp);
            Err(error)
        }
    }
}

fn ensure_overlay(root: &Path, original: &Path) -> io::Result<()> {
    fs::create_dir_all(root.join("resources"))?;
    symlink_if_missing(
        &root.join("resources/views"),
        Path::new("../../../payload/resources/views"),
    )?;
    symlink_if_missing(&root.join("public"), Path::new("../../payload/public"))?;
    link_storage(root, original)
}

fn symlink_if_missing(link: &Path, target: &Path) -> io::Result<()> {
    if link.symlink_metadata().is_ok() {
        return Ok(());
    }
    std::os::unix::fs::symlink(target, link)
}

fn cache_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(xdg);
    }
    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home).join(".cache");
    }
    std::env::temp_dir()
}

fn content_fingerprint() -> String {
    let mut hasher = Sha256::new();
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    hash_files(&mut hasher, EMBEDDED_VIEWS);
    hash_files(&mut hasher, EMBEDDED_PUBLIC);
    hex_prefix(&hasher.finalize())
}

fn hash_files(hasher: &mut Sha256, files: &[(&str, &[u8])]) {
    for (path, bytes) in files {
        hasher.update(path.as_bytes());
        hasher.update(bytes);
    }
}

fn cwd_key(original: &Path) -> String {
    let canonical = original.canonicalize().unwrap_or_else(|_| original.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    hex_prefix(&hasher.finalize())
}

fn hex_prefix(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let mut out = String::with_capacity(16);
    for byte in bytes.iter().take(8) {
        // INTENTIONAL: writing hex into a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn sibling_tmp(root: &Path) -> PathBuf {
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| String::from("frontend"));
    root.with_file_name(format!("{name}.tmp-{}", std::process::id()))
}

fn write_tree(root: &Path, prefix: &str, files: &[(&str, &[u8])]) -> io::Result<()> {
    for (relative, bytes) in files {
        let path = root.join(prefix).join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, bytes)?;
    }
    Ok(())
}

fn link_storage(runtime: &Path, original: &Path) -> io::Result<()> {
    let destination = runtime.join("storage");
    if destination.exists() {
        return Ok(());
    }

    let source = original.join("storage");
    if fs::create_dir_all(&source).is_ok() {
        std::os::unix::fs::symlink(&source, &destination)?;
        return Ok(());
    }

    fs::create_dir_all(destination.join("app"))?;
    fs::create_dir_all(destination.join("logs"))?;
    Ok(())
}
