use std::sync::Arc;

use mcp_server::{DatabaseService, ToolGroup, ToolInfo};

/// Postgres' default, left implicit in the connection label.
/// Width of the status text before the connection target.
const VALUE_COLUMN: usize = 28;
/// Width of the group label in the tool listing.
const GROUP_WIDTH: usize = 9;
/// Column tool names start on, and where wrapped lines resume.
const NAME_COLUMN: usize = 4 + GROUP_WIDTH;
/// Wrap the tool listing at this width.
const WRAP_WIDTH: usize = 72;

/// Run the MCP server over stdio
///
/// Exposes the database as MCP tools on stdin and stdout, for a client that
/// launches charter as a child process — Claude Desktop, Claude Code, or the
/// MCP Inspector.
///
/// Applies the database schema on startup (safe to re-run), and runs a
/// background job worker alongside the session, so a client that only ever
/// launches this command still gets a complete Charter: no separate `charter
/// migrate`, and no queue that fills up with nothing to drain it.
///
/// stdout carries JSON-RPC and nothing else; the startup banner goes to stderr,
/// and only when a terminal is attached. `charter serve` exposes the same tools
/// over HTTP at /mcp instead.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
// `after_long_help` renders only on `--help`, so `-h` stays a terse one-liner.
#[command(after_long_help = config_help())]
pub(crate) struct McpArgs {
    /// Skip applying the database schema on startup
    ///
    /// Shares CHARTER_DISABLE_SCHEMA_INIT with `charter serve`. Set it when
    /// the database is migrated out-of-band and a missing table should be a
    /// hard error rather than something a restart silently creates.
    #[arg(long, env = "CHARTER_DISABLE_SCHEMA_INIT", value_parser = crate::flags::truthy)]
    no_schema_init: bool,
}

impl McpArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        // Captured before the runtime starts so the `async move` block below
        // owns a handle without borrowing `ctx`.
        let telemetry = ctx.telemetry();

        // Two threads: the embedded worker runs independently so it doesn't
        // add client-facing latency. Not `available_parallelism()` — this
        // is a per-client child process, and a desktop app may run several.
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;

        let database_url = crate::settings::database_url()?;
        let server_name = crate::settings::mcp_server_name();

        rt.block_on(async {
            let options = kernel::db::ConnectOptions::new(database_url);
            let pool = kernel::db::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;

            if self.no_schema_init {
                tracing::info!("schema init disabled; assuming an already-migrated database");
            } else {
                kernel::db::migrate(&pool)
                    .await
                    .map_err(crate::CliError::from)?;
            }

            let db = kernel::db::database_for_pool(&pool, Arc::clone(&telemetry));
            let ledger = kernel::ledger::ledger_for_pool(&pool, Arc::clone(&telemetry));

            // Waits until the pool is open and the schema is in place so
            // the connection banner can't lie; goes to stderr (not stdout,
            // the JSON-RPC channel) and only when a human is attached.
            let banner = banner(
                &crate::settings::connection_label(&options.url),
                &mcp_server::tools(),
                server::jobs::QUEUES,
                &server_name,
            );
            crate::output::banner_if_tty(&banner)?;

            // Nothing else consumes the queue in a stdio-only setup, so run a
            // worker for exactly as long as the session lasts.
            let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
            let worker = tokio::spawn(async move {
                server::jobs::worker(pool, telemetry)
                    .run(async move {
                        drop(shutdown_rx.await);
                    })
                    .await
            });

            // The `tracing` subscriber writes to stderr, never stdout, so it
            // can coexist with this module's stdio session.
            let session = DatabaseService::new(db)
                .with_ledger(ledger)
                .strict(mcp_server::strict_from_env())
                .mcp_role(mcp_server::role_from_env())
                .as_stdio()
                .await;

            // A receive error means the worker is already gone; either way the
            // session is over.
            let _ = shutdown_tx.send(());
            match worker.await {
                Ok(Ok(())) => tracing::info!("embedded queue worker stopped"),
                Ok(Err(err)) => tracing::error!(error = %err, "embedded queue worker failed"),
                Err(err) => tracing::error!(error = %err, "embedded queue worker panicked"),
            }

            Ok(session?)
        })
    }
}

/// The `--help` trailer: how to run the server, how to register it with a
/// coding agent, then what to paste into Claude Desktop. The MCP server name
/// comes from `CHARTER_API_NAME` (slugified) or defaults to `charter`.
fn config_help() -> String {
    config_help_for(&crate::settings::mcp_server_name())
}

fn config_help_for(server_name: &str) -> String {
    format!(
        "Examples:\n\
         \x20 charter mcp\n\
         \n\
         Register with a coding agent (from your project directory):\n\
         {agents}\n\
         \n\
         With a .env from `charter setup`:\n\
         \x20 claude mcp add {server_name} -- charter --env-file .env mcp\n\
         \n\
         Or add this to claude_desktop_config.json:\n\
         \n\
         {config}",
        agents = agent_register_commands(server_name),
        config = desktop_config(server_name),
    )
}

/// Agent CLI registration commands. Keep in sync with `setup/clients.rs`.
fn agent_register_commands(server_name: &str) -> String {
    format!(
        "  claude mcp add {server_name} -- charter mcp\n\
         \x20 codex mcp add {server_name} -- charter mcp\n\
         \x20 gemini mcp add -s project {server_name} -- charter mcp"
    )
}

/// The stanza a user pastes into `claude_desktop_config.json`.
fn desktop_config(server_name: &str) -> String {
    format!(
        "{{\n  \"mcpServers\": {{\n    \"{server_name}\": {{\n      \"command\": \"charter\",\n      \
         \"args\": [\"mcp\"]\n    }}\n  }}\n}}"
    )
}

/// The startup banner, as one block ready to write — built as a string, not
/// written line by line, so nothing can interleave with a half-written banner.
fn banner(target: &str, tools: &[ToolInfo], queues: &[&str], server_name: &str) -> String {
    let listing: String = group(tools)
        .into_iter()
        .map(|(group, names)| tool_line(group.label(), &names))
        .collect();

    format!(
        "\n  Charter v{version} (stdio)\n\
         \n  ✓ {status:<VALUE_COLUMN$}{target}\n\
         \x20 ✓ {count} tool{plural} registered\n\
         {listing}\
         \x20 ✓ {worker:<VALUE_COLUMN$}{queues}\n\
         \n  Listening on stdio. Register with a coding agent:\n\
         {agents}\n\
         \n  Or add to Claude Desktop:\n\n\
         {config}\n",
        version = env!("CARGO_PKG_VERSION"),
        status = "database connected",
        count = tools.len(),
        plural = if tools.len() == 1 { "" } else { "s" },
        worker = "worker running",
        queues = queues.join(", "),
        agents = agent_register_commands(server_name),
        config = indent(&desktop_config(server_name)),
    )
}

/// Collapse the (already group-ordered) catalog into one entry per group.
fn group(tools: &[ToolInfo]) -> Vec<(ToolGroup, Vec<&str>)> {
    let mut groups: Vec<(ToolGroup, Vec<&str>)> = Vec::new();
    for tool in tools {
        match groups.last_mut() {
            Some((group, names)) if *group == tool.group => names.push(&tool.name),
            _ => groups.push((tool.group, vec![tool.name.as_str()])),
        }
    }
    groups
}

/// One group's row, wrapped at [`WRAP_WIDTH`] with names hanging under the first.
fn tool_line(label: &str, names: &[&str]) -> String {
    let mut out = format!("    {label:<GROUP_WIDTH$}");
    let mut width = NAME_COLUMN;

    for (i, name) in names.iter().enumerate() {
        // Every name but the last carries the separator, so a wrap always lands
        // after a comma.
        let piece = if i + 1 == names.len() {
            (*name).to_owned()
        } else {
            format!("{name},")
        };

        if i > 0 {
            if width + 1 + piece.len() > WRAP_WIDTH {
                out.push('\n');
                out.push_str(&" ".repeat(NAME_COLUMN));
                width = NAME_COLUMN;
            } else {
                out.push(' ');
                width += 1;
            }
        }

        out.push_str(&piece);
        width += piece.len();
    }

    out.push('\n');
    out
}

/// Indent a block to the banner's left margin, leaving blank lines bare.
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
    use super::*;

    /// Spelled out rather than taken from `server::jobs::QUEUES`, so the
    /// layout assertions below test this module's formatting, not that list.
    const QUEUES: &[&str] = &["default", "imports", "webhooks"];

    fn tool(name: &str, group: ToolGroup) -> ToolInfo {
        ToolInfo {
            name: name.to_owned(),
            group,
        }
    }

    #[test]
    fn banner_matches_the_documented_layout() {
        let tools = [
            tool("get_record", ToolGroup::Data),
            tool("list_records", ToolGroup::Data),
        ];

        let expected = format!(
            "\n  Charter v{} (stdio)\n\
             \n  ✓ database connected          localhost/charter\n\
             \x20 ✓ 2 tools registered\n\
             \x20   data     get_record, list_records\n\
             \x20 ✓ worker running              default, imports, webhooks\n\
             \n  Listening on stdio. Register with a coding agent:\n\
             \x20 claude mcp add charter -- charter mcp\n\
             \x20 codex mcp add charter -- charter mcp\n\
             \x20 gemini mcp add -s project charter -- charter mcp\n\
             \n  Or add to Claude Desktop:\n\n\
             \x20 {{\n\
             \x20   \"mcpServers\": {{\n\
             \x20     \"charter\": {{\n\
             \x20       \"command\": \"charter\",\n\
             \x20       \"args\": [\"mcp\"]\n\
             \x20     }}\n\
             \x20   }}\n\
             \x20 }}\n",
            env!("CARGO_PKG_VERSION")
        );

        assert_eq!(
            banner("localhost/charter", &tools, QUEUES, "charter"),
            expected
        );
    }

    #[test]
    fn banner_uses_a_project_server_name() {
        let banner = banner(
            "db/x",
            &[tool("get_record", ToolGroup::Data)],
            QUEUES,
            "dublin_rentals",
        );

        assert!(
            banner.contains("claude mcp add dublin_rentals -- charter mcp"),
            "{banner}"
        );
        assert!(banner.contains("\"dublin_rentals\": {"), "{banner}");
    }

    #[test]
    fn one_tool_is_not_pluralised() {
        let banner = banner(
            "db/x",
            &[tool("get_record", ToolGroup::Data)],
            QUEUES,
            "charter",
        );
        assert!(banner.contains("✓ 1 tool registered"), "{banner}");
    }

    #[test]
    fn the_worker_line_lists_every_queue() {
        let banner = banner(
            "db/x",
            &[tool("get_record", ToolGroup::Data)],
            QUEUES,
            "charter",
        );

        assert!(
            banner.contains("✓ worker running              default, imports, webhooks\n"),
            "{banner}"
        );
    }

    #[test]
    fn groups_are_listed_once_each_in_order() {
        let tools = [
            tool("create_resource", ToolGroup::Schema),
            tool("create_role", ToolGroup::Schema),
            tool("get_record", ToolGroup::Data),
            tool("create_api_key", ToolGroup::Admin),
        ];

        let banner = banner("db/x", &tools, QUEUES, "charter");

        assert!(banner.contains("    schema   create_resource, create_role\n"));
        assert!(banner.contains("    data     get_record\n"));
        assert!(banner.contains("    admin    create_api_key\n"));
    }

    #[test]
    fn long_tool_lists_hang_under_the_first_name() {
        let names = [
            "create_resource",
            "update_resource",
            "create_relation",
            "create_role",
            "grant_permission",
        ];

        let line = tool_line("schema", &names);

        assert_eq!(
            line,
            "    schema   create_resource, update_resource, create_relation,\n\
             \x20            create_role, grant_permission\n"
        );
        assert!(line.lines().all(|l| l.len() <= WRAP_WIDTH), "{line}");
    }

    #[test]
    fn help_trailer_carries_agent_commands_and_desktop_config() {
        let help = config_help_for("charter");
        assert!(help.starts_with("Examples:\n  charter mcp\n"), "{help}");
        assert!(
            help.contains("claude mcp add charter -- charter mcp"),
            "{help}"
        );
        assert!(
            help.contains("codex mcp add charter -- charter mcp"),
            "{help}"
        );
        assert!(
            help.contains("gemini mcp add -s project charter -- charter mcp"),
            "{help}"
        );
        assert!(
            help.contains("claude mcp add charter -- charter --env-file .env mcp"),
            "{help}"
        );
        assert!(help.contains("claude_desktop_config.json"), "{help}");
        assert!(
            help.find("Register with a coding agent") < help.find("claude_desktop_config.json"),
            "{help}"
        );
        assert!(help.contains("\"command\": \"charter\""));
        assert!(help.contains("\"args\": [\"mcp\"]"));
    }

    #[test]
    fn help_trailer_uses_a_project_server_name() {
        let help = config_help_for("dublin_rentals");

        assert!(
            help.contains("claude mcp add dublin_rentals -- charter mcp"),
            "{help}"
        );
        assert!(
            help.contains("claude mcp add dublin_rentals -- charter --env-file .env mcp"),
            "{help}"
        );
        assert!(help.contains("\"dublin_rentals\": {"), "{help}");
    }

    /// Catches a malformed derive under `cargo test` rather than at first run.
    #[test]
    fn the_derive_is_well_formed() {
        <McpArgs as clap::Args>::augment_args(clap::Command::new("mcp")).debug_assert();
    }
}
