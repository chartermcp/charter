use std::sync::Arc;

use db::Database;
use mcp_server::{DatabaseService, ToolGroup, ToolInfo};

/// The stanza a user pastes into `claude_desktop_config.json`.
const CLAUDE_DESKTOP_CONFIG: &str = r#"{
  "mcpServers": {
    "charter": {
      "command": "charter",
      "args": ["mcp"]
    }
  }
}"#;

/// Postgres' default, left implicit in the connection label.
const DEFAULT_PG_PORT: u16 = 5432;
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
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
// `after_help` renders on both `-h` and `--help`; `after_long_help` renders only
// on `--help`, so `-h` stays a terse one-liner. `charter mcp --help` output is
// unchanged by this switch.
#[command(after_long_help = config_help())]
pub(crate) struct McpArgs {
    /// Skip applying the database schema on startup
    ///
    /// Shares CHARTER_DISABLE_SCHEMA_INIT with `charter serve`, so one variable
    /// governs both. Set it when the database is migrated out-of-band and a
    /// missing table should be a hard error rather than something a restart
    /// silently creates.
    #[arg(long, env = "CHARTER_DISABLE_SCHEMA_INIT", value_parser = crate::flags::truthy)]
    no_schema_init: bool,
}

impl McpArgs {
    // sync entrypoint: dispatch stays uniform across subcommands
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> std::io::Result<()> {
        // Captured before the runtime starts so the `async move` block below
        // owns a handle without borrowing `ctx` across the block.
        let telemetry = ctx.telemetry();

        // Two threads, not one: the embedded worker below is a second
        // independently-progressing concern, and on a current-thread runtime a
        // burst of job work would show up as latency on the client's next tool
        // call. Two rather than `available_parallelism()` because this is a
        // per-client child process — a desktop app may have several running.
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;

        let database_url = crate::settings::database_url()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pg = db::Postgres::connect(&options)
                .await
                .map_err(std::io::Error::other)?;
            // Taken before `pg` moves into the trait object: the schema call
            // and the worker both need the native pool.
            let pool = pg.pool().clone();

            if self.no_schema_init {
                tracing::info!("schema init disabled; assuming an already-migrated database");
            } else {
                db::ensure_schema(&pool, &[ledger::STATEMENTS])
                    .await
                    .map_err(std::io::Error::other)?;
            }

            let db: Arc<dyn Database> = Arc::new(pg);

            // The banner waits until the pool is open and the schema is in
            // place so `✓ postgres connected` can't lie, and goes to stderr
            // because stdout is the JSON-RPC channel. A client that spawns us
            // as a child pipes stderr to its log, where a banner is only noise
            // — so print it for a human only.
            let banner = banner(
                &connection_label(&options.url),
                &mcp_server::tools(),
                server::jobs::QUEUES,
            );
            crate::output::banner_if_tty(&banner)?;

            // Nothing else consumes the queue in a stdio-only setup, so run a
            // worker for exactly as long as the session lasts. The shutdown
            // fires whether `as_stdio` returned cleanly or with an error, so a
            // failed session can't leave the worker holding the runtime open.
            let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
            let worker = tokio::spawn(async move {
                server::jobs::worker(pool, telemetry)
                    .run(async move {
                        drop(shutdown_rx.await);
                    })
                    .await
            });

            // The `tracing` subscriber `cli::run()` installs writes to stderr
            // (see `crate::logging`), never stdout — so it and this module's
            // stdio session can coexist without either corrupting the other's
            // channel.
            let session = DatabaseService::new(db).as_stdio().await;

            // A receive error means the worker is already gone; either way the
            // session is over.
            let _ = shutdown_tx.send(());
            match worker.await {
                Ok(Ok(())) => tracing::info!("embedded queue worker stopped"),
                Ok(Err(err)) => tracing::error!(error = %err, "embedded queue worker failed"),
                Err(err) => tracing::error!(error = %err, "embedded queue worker panicked"),
            }

            session
        })
    }
}

/// The `--help` trailer: how to run the server, then what to paste into Claude
/// Desktop to use it.
fn config_help() -> String {
    format!(
        "Examples:\n  charter mcp\n\n\
         Add this to claude_desktop_config.json:\n\n\
         {CLAUDE_DESKTOP_CONFIG}"
    )
}

/// The startup banner, as one block ready to write.
///
/// Built as a string rather than written line by line so it can be asserted
/// against whole, and so nothing else can interleave with a half-written banner.
fn banner(target: &str, tools: &[ToolInfo], queues: &[&str]) -> String {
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
         \n  Listening on stdio — add to Claude Desktop:\n\n\
         {config}\n",
        version = env!("CARGO_PKG_VERSION"),
        status = "postgres connected",
        count = tools.len(),
        plural = if tools.len() == 1 { "" } else { "s" },
        worker = "worker running",
        queues = queues.join(", "),
        config = indent(CLAUDE_DESKTOP_CONFIG),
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

/// A `host/database` label for a connection URL.
///
/// Hand-parsed rather than handed to `PgConnectOptions`, which fills unset parts
/// from `PGHOST` and friends — the label should describe the URL we were given,
/// not what libpq would make of it. Userinfo is dropped, so a password in
/// `DATABASE_URL` can never reach the terminal.
fn connection_label(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split_once(['?', '#']).map_or(rest, |(head, _)| head);
    let (authority, database) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = split_host_port(authority.rsplit_once('@').map_or(authority, |(_, h)| h));

    let host = if host.is_empty() { "localhost" } else { host };
    let database = if database.is_empty() {
        "postgres"
    } else {
        database
    };

    match port {
        Some(port) if port != DEFAULT_PG_PORT => format!("{host}:{port}/{database}"),
        _ => format!("{host}/{database}"),
    }
}

/// Split `host[:port]`, keeping the bracketed IPv6 form intact.
fn split_host_port(value: &str) -> (&str, Option<u16>) {
    // In `[::1]:5432` only the colon after the closing bracket is a separator.
    let separator = if value.starts_with('[') {
        value.find("]:").map(|i| i + 1)
    } else {
        value.rfind(':')
    };

    let Some(separator) = separator else {
        return (value, None);
    };

    // `find`/`rfind` return char boundaries, so this can't split mid-character.
    let (host, port) = value.split_at(separator);
    port.strip_prefix(':')
        .and_then(|port| port.parse().ok())
        .map_or((value, None), |port| (host, Some(port)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    /// The queue set a real session reports. Spelled out rather than taken
    /// from `server::jobs::QUEUES` so the exact-layout assertion below stays a
    /// statement about *this* module's formatting, not about that list.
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
             \n  ✓ postgres connected          localhost/charter\n\
             \x20 ✓ 2 tools registered\n\
             \x20   data     get_record, list_records\n\
             \x20 ✓ worker running              default, imports, webhooks\n\
             \n  Listening on stdio — add to Claude Desktop:\n\n\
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

        assert_eq!(banner("localhost/charter", &tools, QUEUES), expected);
    }

    #[test]
    fn one_tool_is_not_pluralised() {
        let banner = banner("db/x", &[tool("get_record", ToolGroup::Data)], QUEUES);
        assert!(banner.contains("✓ 1 tool registered"), "{banner}");
    }

    #[test]
    fn the_worker_line_lists_every_queue() {
        let banner = banner("db/x", &[tool("get_record", ToolGroup::Data)], QUEUES);

        // The queues the embedded worker consumes are the one part of the
        // banner a user checks against a job that isn't running.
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

        let banner = banner("db/x", &tools, QUEUES);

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
    fn connection_label_drops_credentials() {
        assert_eq!(
            connection_label("postgres://admin:s3cret@db.internal:5432/charter"),
            "db.internal/charter"
        );
        assert_eq!(
            connection_label("postgres://admin:s3cret@db.internal/charter?sslmode=require"),
            "db.internal/charter"
        );
    }

    #[test]
    fn connection_label_shows_only_a_non_default_port() {
        assert_eq!(
            connection_label("postgres://localhost:5432/charter"),
            "localhost/charter"
        );
        assert_eq!(
            connection_label("postgres://localhost:5433/charter"),
            "localhost:5433/charter"
        );
        assert_eq!(
            connection_label("postgres://user@[::1]:5433/charter"),
            "[::1]:5433/charter"
        );
        assert_eq!(
            connection_label("postgres://[::1]/charter"),
            "[::1]/charter"
        );
    }

    #[test]
    fn connection_label_fills_in_the_implicit_parts() {
        assert_eq!(connection_label("postgres:///charter"), "localhost/charter");
        assert_eq!(
            connection_label("postgres://localhost"),
            "localhost/postgres"
        );
        assert_eq!(connection_label("nonsense"), "nonsense/postgres");
    }

    #[test]
    fn help_trailer_carries_the_config() {
        let help = config_help();
        assert!(help.starts_with("Examples:\n  charter mcp\n"), "{help}");
        assert!(help.contains("claude_desktop_config.json"));
        assert!(
            help.find("Examples:") < help.find("claude_desktop_config.json"),
            "{help}"
        );
        assert!(help.contains("\"command\": \"charter\""));
        assert!(help.contains("\"args\": [\"mcp\"]"));
    }

    /// A `value_parser` whose output type disagrees with `ArgAction::SetTrue` is
    /// a debug-assert failure, so this catches a malformed derive under
    /// `cargo test` rather than at first run.
    #[test]
    fn the_derive_is_well_formed() {
        <McpArgs as clap::Args>::augment_args(clap::Command::new("mcp")).debug_assert();
    }
}
