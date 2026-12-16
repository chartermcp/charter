use laravel::console::{Console, command};
use rmcp::ServiceExt;
use rmcp::transport::stdio;
use serde_json::json;

use crate::mcp::Charter;

use crate::console::error;

/// Serve the registry tools over stdio, so a trusted local MCP client can manage Charter.
///
/// stdout carries the protocol, so this command prints nothing there and reports its status on stderr.
#[command("mcp:stdio")]
pub async fn serve_stdio(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let result = async {
        let service = Charter::new()
            .serve(stdio())
            .await
            .map_err(|error| laravel::Error::msg(format!("could not start the MCP server: {error}")))?;

        console.info("Charter MCP server is running on stdio.");

        service
            .waiting()
            .await
            .map_err(|error| laravel::Error::msg(format!("the MCP server stopped unexpectedly: {error}")))?;

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

/// Print the commands and config that register the stdio MCP server with common clients.
#[command("mcp:instructions")]
pub async fn print_mcp_instructions(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let result = async {
        let executable = std::env::current_exe()
            .map_err(|error| laravel::Error::msg(format!("could not find the charter executable: {error}")))?;
        let directory = std::env::current_dir()
            .map_err(|error| laravel::Error::msg(format!("could not find the working directory: {error}")))?;

        // The server reads its .env and config relative to the project, so clients must launch it from there.
        let script = format!(
            "cd {} && exec {} mcp:stdio",
            shell_quote(&directory.to_string_lossy()),
            shell_quote(&executable.to_string_lossy()),
        );
        let launch = format!("sh -c {}", shell_quote(&script));
        let vscode = json!({ "name": "charter", "command": "sh", "args": ["-c", script] });
        let servers = json!({ "mcpServers": { "charter": { "command": "sh", "args": ["-c", script] } } });

        console.line(
            "Charter serves its registry tools over stdio to trusted local clients. Register it with your client:",
        );

        for (client, command) in [
            ("Claude Code", format!("claude mcp add charter -- {launch}")),
            ("Codex", format!("codex mcp add charter -- {launch}")),
            (
                "VS Code",
                format!("code --add-mcp {}", shell_quote(&vscode.to_string())),
            ),
        ] {
            console.line("");
            console.line(client);
            console.line(format!("  {command}"));
        }

        console.line("");
        console.line("Claude Desktop, Cursor, Windsurf and other clients that read an mcpServers config");
        console.line("(claude_desktop_config.json, .cursor/mcp.json, ...)");
        for line in format!("{servers:#}").lines() {
            console.line(format!("  {line}"));
        }

        console.line("");
        console.line("Remote clients such as ChatGPT connect over HTTP instead: point them at the /mcp endpoint of");
        console.line("your Charter URL and send an access token as `Authorization: Bearer <token>`.");
        console.line("Each caller gets record tools for the resources their roles reach, and holders of the");
        console.line("CHARTER_MCP_ADMIN_ROLE role (default `admin`) also get the registry tools.");

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

/// Quote `value` as a single POSIX shell word, leaving plain words as they are.
fn shell_quote(value: &str) -> String {
    let is_plain = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./:@%+=,".contains(c));

    if is_plain {
        return value.to_owned();
    }

    format!("'{}'", value.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::shell_quote;

    #[test]
    fn plain_words_are_left_alone() {
        assert_eq!(shell_quote("/usr/local/bin/charter"), "/usr/local/bin/charter");
    }

    #[test]
    fn spaces_and_quotes_are_escaped_as_one_word() {
        assert_eq!(shell_quote("/My Projects/charter"), "'/My Projects/charter'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
    }
}
