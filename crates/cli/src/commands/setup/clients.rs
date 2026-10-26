//! Detects AI coding agent CLIs on `PATH` and prints (never runs) the command
//! that registers `charter mcp` with each one, so a freshly scaffolded
//! project can be wired up without the user hand-editing a config file.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::output;

/// One agent CLI Charter knows how to register itself with: the binary to
/// look for, its display label, and how to render the registration command
/// for a resolved `charter` invocation, an absolute `.env` path, and the
/// MCP server name (from the project slug).
struct Client {
    binary: &'static str,
    label: &'static str,
    render: fn(&str, &str, &str) -> String,
}

/// `--` appears in every rendered command because `--env-file` starts with
/// `--` and would otherwise be swallowed by the client's own argument
/// parser — gemini's docs call the separator optional, but it isn't.
const CLIENTS: &[Client] = &[
    Client {
        binary: "claude",
        label: "Claude Code",
        render: claude_command,
    },
    Client {
        binary: "codex",
        label: "Codex CLI",
        render: codex_command,
    },
    Client {
        binary: "gemini",
        label: "Gemini CLI",
        render: gemini_command,
    },
];

fn claude_command(charter: &str, env_path: &str, server_name: &str) -> String {
    format!("claude mcp add {server_name} -- {charter} --env-file {env_path} mcp")
}

fn codex_command(charter: &str, env_path: &str, server_name: &str) -> String {
    format!("codex mcp add {server_name} -- {charter} --env-file {env_path} mcp")
}

fn gemini_command(charter: &str, env_path: &str, server_name: &str) -> String {
    format!("gemini mcp add -s project {server_name} -- {charter} --env-file {env_path} mcp")
}

/// Whether `cmd` is an executable file in some directory on `PATH`.
///
/// A pure directory walk, not a subprocess: a status printout must never be
/// able to hang, emit noise, or make a network call the way running a
/// third-party CLI with `--version` can.
pub(super) fn on_path(cmd: &str) -> bool {
    on_path_in(std::env::var_os("PATH").as_deref(), cmd)
}

fn on_path_in(path: Option<&std::ffi::OsStr>, cmd: &str) -> bool {
    let Some(path) = path else { return false };
    std::env::split_paths(path).any(|dir| is_executable_in(&dir, cmd))
}

#[cfg(unix)]
fn is_executable_in(dir: &Path, cmd: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(dir.join(cmd))
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(windows)]
fn is_executable_in(dir: &Path, cmd: &str) -> bool {
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_owned());
    pathext
        .split(';')
        .any(|ext| dir.join(format!("{cmd}{ext}")).is_file())
}

/// How to invoke `charter` itself from a printed command, and a warning to
/// surface first when the answer isn't simply `"charter"`.
///
/// Both dependencies are injected — real detection is `on_path` and
/// `std::env::current_exe` — so this is unit-testable without touching the
/// real `PATH` or process.
fn charter_invocation(
    on_path: impl Fn(&str) -> bool,
    current_exe: impl Fn() -> std::io::Result<PathBuf>,
) -> (String, Option<String>) {
    if on_path("charter") {
        return ("charter".to_owned(), None);
    }

    current_exe().map_or_else(|_| unlocatable(), located)
}

/// The invocation for a charter we found on disk but not on `PATH`.
fn located(path: PathBuf) -> (String, Option<String>) {
    // Canonicalizing can fail on an odd filesystem or a path that no longer
    // exists; either way, fall back to what we already have rather than let a
    // status printout error out.
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let invocation = path.display().to_string();
    let warning = if is_build_artifact(&path) {
        format!(
            "charter is not on PATH; falling back to the build artifact at \
             {invocation}, which breaks after `cargo clean` or if this checkout moves"
        )
    } else {
        format!(
            "charter is not on PATH; the printed command hardcodes its current \
             location: {invocation}"
        )
    };
    (invocation, Some(warning))
}

/// The invocation when charter cannot locate itself at all.
fn unlocatable() -> (String, Option<String>) {
    (
        "charter".to_owned(),
        Some(
            "could not determine charter's own location; the printed command assumes \
             charter is on PATH"
                .to_owned(),
        ),
    )
}

/// Whether `path` looks like a `cargo build` output rather than an installed
/// binary — a `target/debug` or `target/release` component anywhere in it.
fn is_build_artifact(path: &Path) -> bool {
    let parts: Vec<&str> = path
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect();
    parts
        .windows(2)
        .any(|w| w[0] == "target" && (w[1] == "debug" || w[1] == "release"))
}

/// Detect installed agent CLIs and print, to stderr, the commands that
/// register Admin MCP and Resource MCP — or a generic config snippet when
/// none are found. `server_name` is the project slug used as the MCP server id.
pub(super) fn report_registration_commands(
    project_dir: &Path,
    server_name: &str,
) -> crate::Result<()> {
    // `project_dir` may have been given as a relative PATH argument, so the
    // printed command needs an absolute `.env` to work from any directory.
    let env_path = std::fs::canonicalize(project_dir)
        .map_or_else(|_| project_dir.join(".env"), |dir| dir.join(".env"));
    let env_path_str = env_path.display().to_string();

    let (charter, warning) = charter_invocation(on_path, std::env::current_exe);
    if let Some(warning) = warning {
        output::warn(format_args!("{warning}"))?;
    }

    let found: Vec<(&str, String)> = CLIENTS
        .iter()
        .filter(|client| on_path(client.binary))
        .map(|client| {
            (
                client.label,
                (client.render)(&charter, &env_path_str, server_name),
            )
        })
        .collect();

    let block = render_block(&found, &env_path, &charter, server_name);
    output::status(format_args!("{block}"))?;

    // Resource MCP needs a user API key; print registration separately so an
    // operator can wire end-user agents after minting CHARTER_API_KEY.
    let api_block = render_api_block(&found, &charter, &env_path_str, server_name);
    output::status(format_args!("{api_block}"))
}

/// Assemble the printed block from an already-resolved client list, so the
/// formatting is testable without touching the real `PATH` or filesystem.
fn render_block(
    found: &[(&str, String)],
    env_path: &Path,
    charter: &str,
    server_name: &str,
) -> String {
    if found.is_empty() {
        return format!(
            "\nNo supported agent CLI found on PATH (looked for claude, codex, gemini).\n\
             Add this to your MCP client's config by hand (Admin MCP):\n\n{}",
            indent(&fallback_config(charter, env_path, server_name))
        );
    }

    let mut out = String::from("\nDetected AI coding agents on PATH — Admin MCP (schema):\n");
    for (label, command) in found {
        let _ = write!(out, "\n  \u{2713} {label}\n      {command}\n");
    }
    out.push_str("\nRun one of the commands above, then ask the agent to build your API.");
    out
}

fn render_api_block(
    found: &[(&str, String)],
    charter: &str,
    env_path: &str,
    server_name: &str,
) -> String {
    let api_name = format!("{server_name}-api");
    if found.is_empty() {
        return format!(
            "\nResource MCP (record CRUD as your API key) — add after minting CHARTER_API_KEY:\n\n\
             {}",
            indent(&fallback_api_config(charter, env_path, &api_name))
        );
    }

    let mut out =
        String::from("\nResource MCP (record CRUD as your API key) — set CHARTER_API_KEY first:\n");
    for (label, _) in found {
        let command = match *label {
            "Claude Code" => format!(
                "claude mcp add {api_name} -e CHARTER_API_KEY -- {charter} --env-file {env_path} mcp api"
            ),
            "Codex CLI" => format!(
                "codex mcp add {api_name} --env CHARTER_API_KEY -- {charter} --env-file {env_path} mcp api"
            ),
            "Gemini CLI" => format!(
                "gemini mcp add -s project {api_name} -- {charter} --env-file {env_path} mcp api"
            ),
            other => format!("{other}: charter --env-file {env_path} mcp api"),
        };
        let _ = write!(out, "\n  \u{2713} {label}\n      {command}\n");
    }
    out.push_str(
        "\nMint a key with `charter api-keys create`, export CHARTER_API_KEY, then run a command above.",
    );
    out
}

fn fallback_api_config(charter: &str, env_path: &str, server_name: &str) -> String {
    let command = json_string(charter);
    let env = json_string(env_path);
    let name = json_string(server_name);
    format!(
        "{{\n  \"mcpServers\": {{\n    {name}: {{\n      \"command\": {command},\n      \
         \"args\": [\"--env-file\", {env}, \"mcp\", \"api\"],\n      \
         \"env\": {{ \"CHARTER_API_KEY\": \"crt_…\" }}\n    }}\n  }}\n}}"
    )
}

/// The generic MCP client config, for when no known agent CLI was found.
fn fallback_config(charter: &str, env_path: &Path, server_name: &str) -> String {
    let command = json_string(charter);
    let env = json_string(&env_path.display().to_string());
    let name = json_string(server_name);
    format!(
        "{{\n  \"mcpServers\": {{\n    {name}: {{\n      \"command\": {command},\n      \
         \"args\": [\"--env-file\", {env}, \"mcp\"]\n    }}\n  }}\n}}"
    )
}

/// A value as a quoted JSON string literal. Goes through `serde_json` so a
/// Windows path's backslashes come out escaped rather than breaking the
/// surrounding document.
fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

/// Indent a block two spaces, leaving blank lines bare.
fn indent(block: &str) -> String {
    block
        .lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("  {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("charter-clients-{name}"));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn claude_command_carries_the_separator_and_env_file() {
        assert_eq!(
            claude_command("charter", "/abs/.env", "dublin_rentals"),
            "claude mcp add dublin_rentals -- charter --env-file /abs/.env mcp"
        );
    }

    #[test]
    fn codex_command_carries_the_separator_and_env_file() {
        assert_eq!(
            codex_command("charter", "/abs/.env", "dublin_rentals"),
            "codex mcp add dublin_rentals -- charter --env-file /abs/.env mcp"
        );
    }

    #[test]
    fn gemini_command_scopes_to_the_project_and_carries_the_separator() {
        assert_eq!(
            gemini_command("charter", "/abs/.env", "dublin_rentals"),
            "gemini mcp add -s project dublin_rentals -- charter --env-file /abs/.env mcp"
        );
    }

    #[test]
    fn on_path_in_with_no_path_is_false() {
        assert!(!on_path_in(None, "charter"));
    }

    #[test]
    fn on_path_in_finds_an_executable_file_in_a_fabricated_path() {
        let dir = scratch_dir("executable");
        let file = dir.join("mycmd");
        fs::write(&file, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let found = on_path_in(Some(dir.as_os_str()), "mycmd");

        fs::remove_dir_all(&dir).unwrap();
        assert!(found);
    }

    #[test]
    fn on_path_in_rejects_a_non_executable_file_with_the_same_name() {
        let dir = scratch_dir("non-executable");
        let file = dir.join("mycmd");
        fs::write(&file, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        }

        let found = on_path_in(Some(dir.as_os_str()), "mycmd");

        fs::remove_dir_all(&dir).unwrap();
        assert!(!found);
    }

    #[test]
    fn charter_invocation_prefers_a_bare_command_when_on_path() {
        let (invocation, warning) = charter_invocation(|_| true, || Ok(PathBuf::from("/unused")));

        assert_eq!(invocation, "charter");
        assert!(warning.is_none());
    }

    #[test]
    fn charter_invocation_warns_about_a_build_artifact() {
        let exe = PathBuf::from("/tmp/charter-clients-nonexistent/target/debug/charter");
        let (invocation, warning) = charter_invocation(|_| false, move || Ok(exe.clone()));

        assert!(invocation.ends_with("target/debug/charter"), "{invocation}");
        let warning = warning.expect("expected a warning");
        assert!(warning.contains("build artifact"), "{warning}");
        assert!(warning.contains("cargo clean"), "{warning}");
    }

    #[test]
    fn charter_invocation_falls_back_when_current_exe_fails() {
        let (invocation, warning) =
            charter_invocation(|_| false, || Err(std::io::Error::other("no current exe")));

        assert_eq!(invocation, "charter");
        assert!(warning.is_some_and(|w| w.contains("PATH")));
    }

    #[test]
    fn render_block_lists_detected_clients() {
        let found = vec![
            (
                "Claude Code",
                "claude mcp add dublin_rentals -- charter --env-file /abs/.env mcp".to_owned(),
            ),
            (
                "Codex CLI",
                "codex mcp add dublin_rentals -- charter --env-file /abs/.env mcp".to_owned(),
            ),
        ];
        let env_path = Path::new("/abs/.env");

        let block = render_block(&found, env_path, "charter", "dublin_rentals");

        assert!(
            block.contains("Detected AI coding agents on PATH — Admin MCP"),
            "{block}"
        );
        assert!(block.contains("✓ Claude Code"), "{block}");
        assert!(
            block.contains("claude mcp add dublin_rentals -- charter --env-file /abs/.env mcp"),
            "{block}"
        );
        assert!(block.contains("✓ Codex CLI"), "{block}");
        assert!(
            block.contains("codex mcp add dublin_rentals -- charter --env-file /abs/.env mcp"),
            "{block}"
        );
    }

    #[test]
    fn the_fallback_config_escapes_a_windows_style_path() {
        let block = render_block(
            &[],
            Path::new(r"C:\Users\dev\api\.env"),
            r"C:\bin\charter.exe",
            "charter",
        );

        assert!(block.contains(r"C:\\bin\\charter.exe"), "{block}");
        let (_, rest) = block.split_once('{').expect("a json snippet");
        serde_json::from_str::<serde_json::Value>(&format!("{{{rest}"))
            .expect("the snippet must be valid json");
    }

    #[test]
    fn render_block_falls_back_to_json_when_nothing_is_found() {
        let env_path = Path::new("/abs/.env");

        let block = render_block(&[], env_path, "charter", "dublin_rentals");

        assert!(
            block.contains("No supported agent CLI found on PATH"),
            "{block}"
        );
        assert!(block.contains("claude"), "{block}");
        assert!(block.contains("codex"), "{block}");
        assert!(block.contains("gemini"), "{block}");
        assert!(block.contains("\"command\": \"charter\""), "{block}");
        assert!(block.contains("\"dublin_rentals\":"), "{block}");
        assert!(
            block.contains("\"args\": [\"--env-file\", \"/abs/.env\", \"mcp\"]"),
            "{block}"
        );
    }

    #[test]
    fn render_api_block_lists_resource_mcp_commands() {
        let found = vec![("Claude Code", "unused".to_owned())];
        let block = render_api_block(&found, "charter", "/abs/.env", "dublin_rentals");
        assert!(block.contains("Resource MCP"), "{block}");
        assert!(
            block.contains(
                "claude mcp add dublin_rentals-api -e CHARTER_API_KEY -- charter --env-file /abs/.env mcp api"
            ),
            "{block}"
        );
    }
}
