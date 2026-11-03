use std::sync::Arc;

use base64::Engine as _;
use clap::Subcommand;
use kernel::access_token::{self, AccessTokenError};
use kernel::db::auth::{ApiKeys, Users};
use kernel::v1::Actor;
use mcp_server::{ApiService, DatabaseService, ToolGroup, ToolInfo};
use server::tokens;

/// Postgres' default, left implicit in the connection label.
/// Width of the status text before the connection target.
const VALUE_COLUMN: usize = 28;
/// Width of the group label in the tool listing.
const GROUP_WIDTH: usize = 9;
/// Column tool names start on, and where wrapped lines resume.
const NAME_COLUMN: usize = 4 + GROUP_WIDTH;
/// Wrap the tool listing at this width.
const WRAP_WIDTH: usize = 72;

/// Run an MCP server over stdio
///
/// Without a subcommand, serves the admin/operator tool surface (schema plus
/// data reads as CHARTER_MCP_ROLE). `charter mcp api` serves the end-user
/// Resource MCP: record CRUD as the principal named by CHARTER_API_KEY or
/// --api-key (a crt_… key or Bearer access token).
///
/// stdout carries JSON-RPC and nothing else; the startup banner goes to stderr,
/// and only when a terminal is attached. `charter serve` exposes admin tools at
/// /mcp and Resource MCP at /v1/mcp.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = config_help())]
pub(crate) struct McpArgs {
    #[command(subcommand)]
    command: Option<McpCommand>,

    /// Skip applying the database schema on startup
    ///
    /// Shares CHARTER_DISABLE_SCHEMA_INIT with `charter serve`. Set it when
    /// the database is migrated out-of-band and a missing table should be a
    /// hard error rather than something a restart silently creates.
    #[arg(long, env = "CHARTER_DISABLE_SCHEMA_INIT", value_parser = crate::flags::truthy)]
    no_schema_init: bool,
}

#[derive(Subcommand, Debug)]
enum McpCommand {
    /// Resource MCP: record CRUD as an API principal
    ///
    /// Authenticates with `CHARTER_API_KEY` or `--api-key` (a crt_… API key, or a
    /// short-lived access token). Every tool call enforces that user's role
    /// and permissions — the same rules as REST /v1. No schema or admin tools.
    Api(McpApiArgs),
}

/// Flags for `charter mcp api`.
#[derive(clap::Args, Debug)]
struct McpApiArgs {
    /// API key (crt_…) or access token for the Resource MCP principal
    ///
    /// Prefer the environment variable in agent configs so the key is not
    /// visible on the process argv.
    #[arg(long, env = "CHARTER_API_KEY")]
    api_key: Option<String>,
}

impl McpArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        match &self.command {
            None => self.run_admin(ctx),
            Some(McpCommand::Api(api)) => self.run_api(ctx, api),
        }
    }

    fn run_admin(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        let telemetry = ctx.telemetry();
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

            let banner = banner(
                &crate::settings::connection_label(&options.url),
                &mcp_server::tools(),
                server::jobs::QUEUES,
                &server_name,
                false,
            );
            crate::output::banner_if_tty(&banner)?;

            let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
            let worker = tokio::spawn(async move {
                server::jobs::worker(pool, telemetry)
                    .run(async move {
                        drop(shutdown_rx.await);
                    })
                    .await
            });

            let session = DatabaseService::new(db)
                .with_ledger(ledger)
                .strict(mcp_server::strict_from_env())
                .mcp_role(mcp_server::role_from_env())
                .as_stdio()
                .await;

            let _ = shutdown_tx.send(());
            match worker.await {
                Ok(Ok(())) => tracing::info!("embedded queue worker stopped"),
                Ok(Err(err)) => tracing::error!(error = %err, "embedded queue worker failed"),
                Err(err) => tracing::error!(error = %err, "embedded queue worker panicked"),
            }

            Ok(session?)
        })
    }

    fn run_api(&self, ctx: &crate::Ctx, api: &McpApiArgs) -> crate::Result<()> {
        let telemetry = ctx.telemetry();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;

        let database_url = crate::settings::database_url()?;
        let server_name = format!("{}-api", crate::settings::mcp_server_name());
        let credential = api
            .api_key
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                crate::CliError::new(
                    crate::Code::ArgsMissingRequired,
                    "Resource MCP needs an API principal",
                )
                .with_step("Pass --api-key crt_… or set CHARTER_API_KEY.")
                .with_step(
                    "Mint a key with `charter api-keys create` or sign in and use an access token.",
                )
            })?;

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
            let queue: Arc<dyn kernel::jobs::Queue> = match &pool {
                kernel::db::Pool::Postgres(pg) => {
                    Arc::new(kernel::jobs::PostgresQueue::new(pg.clone()))
                }
                kernel::db::Pool::Sqlite(sqlite) => {
                    Arc::new(kernel::jobs::SqliteQueue::new(sqlite.clone()))
                }
            };

            let actor = resolve_actor(Arc::clone(&db), &credential).await?;

            let banner = banner(
                &crate::settings::connection_label(&options.url),
                &mcp_server::api_tools(),
                server::jobs::QUEUES,
                &server_name,
                true,
            );
            crate::output::banner_if_tty(&banner)?;

            let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
            let worker_pool = pool.clone();
            let worker_telemetry = Arc::clone(&telemetry);
            let worker = tokio::spawn(async move {
                server::jobs::worker(worker_pool, worker_telemetry)
                    .run(async move {
                        drop(shutdown_rx.await);
                    })
                    .await
            });

            let session = ApiService::with_deps(
                db,
                ledger,
                queue,
                Arc::new(kernel::v1::NoopWebhookDispatch),
                Arc::new(kernel::v1::NoopLifecycleBroadcast),
            )
            .with_actor(actor)
            .strict(mcp_server::strict_from_env())
            .as_stdio()
            .await;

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

/// Resolve `credential` (API key or access token) to a data-plane [`Actor`].
async fn resolve_actor(
    db: Arc<dyn kernel::db::Database>,
    credential: &str,
) -> crate::Result<Actor> {
    let credential = credential.trim();
    if access_token::looks_like_access_token(credential) {
        return resolve_access_token_actor(db, credential).await;
    }

    let hashed = tokens::hash_api_key(credential);
    let Some(row) = ApiKeys::new(Arc::clone(&db))
        .find_by_hash(&hashed)
        .await
        .map_err(crate::CliError::from)?
    else {
        return Err(crate::CliError::new(
            crate::Code::LookupNotFound,
            "API key was not recognized",
        )
        .with_step("Check CHARTER_API_KEY / --api-key, or mint a new key."));
    };

    if let Some(expires_at) = row.expires_at
        && expires_at <= chrono::Utc::now()
    {
        return Err(
            crate::CliError::new(crate::Code::LookupNotFound, "API key has expired")
                .with_step("Mint a new key with `charter api-keys create`."),
        );
    }

    let Some(user) = Users::new(db)
        .get(row.user_id)
        .await
        .map_err(crate::CliError::from)?
    else {
        return Err(crate::CliError::new(
            crate::Code::LookupNotFound,
            "API key has no matching user",
        )
        .with_step("The key's user may have been deleted."));
    };

    if user.is_actively_banned() {
        return Err(
            crate::CliError::new(crate::Code::LookupNotFound, "user is banned")
                .with_step("Unban the user before using Resource MCP."),
        );
    }

    Ok(Actor {
        user_id: user.id,
        role: user.role,
        label: user.name,
    })
}

async fn resolve_access_token_actor(
    db: Arc<dyn kernel::db::Database>,
    token: &str,
) -> crate::Result<Actor> {
    let key_bytes = token_signing_key_from_env()?;
    let key = access_token::key_from_bytes(key_bytes.as_slice()).map_err(|err| {
        crate::CliError::new(
            crate::Code::ConfigInvalidEnv,
            format!("invalid token signing key: {err}"),
        )
        .with_step("Check TOKEN_SIGNING_KEY / COOKIE_SIGNING_KEY.")
    })?;

    let claims = access_token::verify(&key, token).map_err(|err| match err {
        AccessTokenError::Expired => {
            crate::CliError::new(crate::Code::LookupNotFound, "access token has expired")
                .with_step("Exchange an API key for a fresh token via POST /api/auth/exchange.")
        }
        AccessTokenError::Invalid | AccessTokenError::Malformed => crate::CliError::new(
            crate::Code::LookupNotFound,
            "access token was not recognized",
        )
        .with_step("Pass a crt_… API key, or a token minted by this Charter deployment."),
    })?;

    let Some(user) = Users::new(db)
        .get(claims.user_id)
        .await
        .map_err(crate::CliError::from)?
    else {
        return Err(crate::CliError::new(
            crate::Code::LookupNotFound,
            "access token has no matching user",
        )
        .with_step("The token's user may have been deleted."));
    };

    if user.token_version != claims.token_version {
        return Err(
            crate::CliError::new(crate::Code::LookupNotFound, "access token was revoked")
                .with_step("Sign in again or exchange a fresh API key."),
        );
    }

    if user.is_actively_banned() {
        return Err(
            crate::CliError::new(crate::Code::LookupNotFound, "user is banned")
                .with_step("Unban the user before using Resource MCP."),
        );
    }

    Ok(Actor {
        user_id: user.id,
        role: user.role,
        label: user.name,
    })
}

/// 32-byte PASETO key: explicit `TOKEN_SIGNING_KEY`, else derived from
/// `COOKIE_SIGNING_KEY` (same rule as the HTTP server).
fn token_signing_key_from_env() -> crate::Result<[u8; 32]> {
    if let Ok(raw) = std::env::var("TOKEN_SIGNING_KEY")
        && !raw.is_empty()
    {
        if raw.len() == 32 {
            let mut key = [0u8; 32];
            key.copy_from_slice(raw.as_bytes());
            return Ok(key);
        }
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(raw.as_bytes())
            .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(raw.as_bytes()))
            .map_err(|_| {
                crate::CliError::new(
                    crate::Code::ConfigInvalidEnv,
                    "TOKEN_SIGNING_KEY must be 32 raw bytes or base64 of 32 bytes",
                )
            })?;
        if decoded.len() != 32 {
            return Err(crate::CliError::new(
                crate::Code::ConfigInvalidEnv,
                format!(
                    "TOKEN_SIGNING_KEY must decode to exactly 32 bytes (got {})",
                    decoded.len()
                ),
            ));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&decoded);
        return Ok(key);
    }

    let cookie = std::env::var("COOKIE_SIGNING_KEY").map_err(|_| {
        crate::CliError::new(
            crate::Code::ConfigMissingEnv,
            "COOKIE_SIGNING_KEY is not set",
        )
        .with_step(
            "Set COOKIE_SIGNING_KEY to verify access tokens (or pass a crt_… API key instead).",
        )
    })?;
    Ok(access_token::derive_token_key(cookie.as_bytes()))
}

fn config_help() -> String {
    config_help_for(&crate::settings::mcp_server_name())
}

fn config_help_for(server_name: &str) -> String {
    let api_name = format!("{server_name}-api");
    format!(
        "Examples:\n\
         \x20 charter mcp\n\
         \x20 charter mcp api --api-key \"$CHARTER_API_KEY\"\n\
         \n\
         Admin MCP (schema tools) — register with a coding agent:\n\
         {admin_agents}\n\
         \n\
         Resource MCP (record CRUD as your API key):\n\
         {api_agents}\n\
         \n\
         With a .env from `charter setup`:\n\
         \x20 claude mcp add {server_name} -- charter --env-file .env mcp\n\
         \x20 claude mcp add {api_name} -e CHARTER_API_KEY -- charter --env-file .env mcp api\n\
         \n\
         Or add this to claude_desktop_config.json for Resource MCP:\n\
         \n\
         {config}",
        admin_agents = agent_register_commands(server_name, false),
        api_agents = agent_register_commands(server_name, true),
        config = desktop_config(&api_name, true),
    )
}

fn agent_register_commands(server_name: &str, api: bool) -> String {
    let (name, args) = if api {
        (format!("{server_name}-api"), "mcp api")
    } else {
        (server_name.to_owned(), "mcp")
    };
    if api {
        format!(
            "  claude mcp add {name} -e CHARTER_API_KEY -- charter {args}\n\
             \x20 codex mcp add {name} --env CHARTER_API_KEY -- charter {args}\n\
             \x20 gemini mcp add -s project {name} -- charter {args}"
        )
    } else {
        format!(
            "  claude mcp add {name} -- charter {args}\n\
             \x20 codex mcp add {name} -- charter {args}\n\
             \x20 gemini mcp add -s project {name} -- charter {args}"
        )
    }
}

fn desktop_config(server_name: &str, api: bool) -> String {
    if api {
        format!(
            "{{\n  \"mcpServers\": {{\n    \"{server_name}\": {{\n      \"command\": \"charter\",\n      \
             \"args\": [\"mcp\", \"api\"],\n      \"env\": {{\n        \"CHARTER_API_KEY\": \"crt_…\"\n      }}\n    }}\n  }}\n}}"
        )
    } else {
        format!(
            "{{\n  \"mcpServers\": {{\n    \"{server_name}\": {{\n      \"command\": \"charter\",\n      \
             \"args\": [\"mcp\"]\n    }}\n  }}\n}}"
        )
    }
}

fn banner(
    target: &str,
    tools: &[ToolInfo],
    queues: &[&str],
    server_name: &str,
    api: bool,
) -> String {
    let listing: String = group(tools)
        .into_iter()
        .map(|(group, names)| tool_line(group.label(), &names))
        .collect();

    let kind = if api { "stdio api" } else { "stdio" };

    format!(
        "\n  Charter v{version} ({kind})\n\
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
        agents =
            agent_register_commands(server_name.strip_suffix("-api").unwrap_or(server_name), api),
        config = indent(&desktop_config(server_name, api)),
    )
}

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

fn tool_line(label: &str, names: &[&str]) -> String {
    let mut out = format!("    {label:<GROUP_WIDTH$}");
    let mut width = NAME_COLUMN;

    for (i, name) in names.iter().enumerate() {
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
            banner("localhost/charter", &tools, QUEUES, "charter", false),
            expected
        );
    }

    #[test]
    fn api_banner_mentions_resource_mcp_registration() {
        let banner = banner(
            "db/x",
            &[tool("get_record", ToolGroup::Data)],
            QUEUES,
            "charter-api",
            true,
        );
        assert!(banner.contains("(stdio api)"), "{banner}");
        assert!(
            banner.contains("claude mcp add charter-api -e CHARTER_API_KEY -- charter mcp api"),
            "{banner}"
        );
        assert!(banner.contains("\"args\": [\"mcp\", \"api\"]"), "{banner}");
    }

    #[test]
    fn help_trailer_covers_admin_and_api() {
        let help = config_help_for("charter");
        assert!(help.contains("charter mcp api --api-key"), "{help}");
        assert!(
            help.contains("claude mcp add charter-api -e CHARTER_API_KEY -- charter mcp api"),
            "{help}"
        );
        assert!(
            help.contains("claude mcp add charter -- charter mcp"),
            "{help}"
        );
    }

    #[test]
    fn the_derive_is_well_formed() {
        <McpArgs as clap::Args>::augment_args(clap::Command::new("mcp")).debug_assert();
    }

    #[test]
    fn mcp_api_parses() {
        use clap::Parser;
        #[derive(Parser, Debug)]
        struct Wrap {
            #[command(flatten)]
            mcp: McpArgs,
        }
        let wrap = Wrap::try_parse_from(["mcp", "api", "--api-key", "crt_test"]).expect("parse");
        assert!(matches!(wrap.mcp.command, Some(McpCommand::Api(_))));
    }
}
