//! `snaapi resource …` — HTTP client subcommands for the admin resource
//! registry (`/v1/metadata/resources`).
//!
//! Unlike the database-facing subcommands (`import`, `export`, `serve`, …),
//! these talk to a *running* server over HTTP using the global `--endpoint`
//! and `--api-key` flags. The key must belong to an admin-role user, since the
//! metadata routes are guarded by `require_admin` server-side.
//!
//! Wire contract (see `crates/metadata`): requests are flat JSON
//! (`{"enabled": true}`), responses are JSON:API enveloped
//! (`{"data": {"type", "id", "attributes"}}`), and errors come back as
//! `{"errors": [{"status", "code", "title", "detail"}]}`.

use clap::Subcommand;
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::CliError;

#[derive(Subcommand)]
pub(crate) enum ResourceCommand {
    /// List all resources
    List {
        /// Print the raw JSON:API response instead of a table
        #[arg(long)]
        json: bool,
    },
    /// Show a single resource by UUID or name
    Info {
        /// Resource UUID or name
        id: String,
        /// Print the raw JSON:API response instead of a summary
        #[arg(long)]
        json: bool,
    },
    /// Enable a resource by UUID or name
    Enable {
        /// Resource UUID or name
        id: String,
        /// Print the raw JSON:API response instead of a summary
        #[arg(long)]
        json: bool,
    },
}

pub(crate) async fn run(
    command: ResourceCommand,
    endpoint: &str,
    api_key: Option<&str>,
) -> Result<(), CliError> {
    let api_key = api_key.ok_or("an API key is required: pass --api-key or set CHARTER_API_KEY")?;
    let base = endpoint.trim_end_matches('/');
    let client = Client::new();

    match command {
        ResourceCommand::List { json } => list(&client, base, api_key, json).await,
        ResourceCommand::Info { id, json } => info(&client, base, api_key, &id, json).await,
        ResourceCommand::Enable { id, json } => enable(&client, base, api_key, &id, json).await,
    }
}

/// `GET /v1/metadata/resources` — list every resource as a table (or raw JSON).
async fn list(client: &Client, base: &str, api_key: &str, json: bool) -> Result<(), CliError> {
    let body = send(client.get(format!("{base}/v1/metadata/resources")), api_key).await?;

    if json {
        print_json(&body);
        return Ok(());
    }

    let Some(rows) = body
        .get("data")
        .and_then(Value::as_array)
        .filter(|r| !r.is_empty())
    else {
        println!("no resources");
        return Ok(());
    };

    // The id column is a fixed-width 36-char UUID; size the name column to the
    // widest name (min 4 for the "NAME" header) so ENABLED lines up.
    let name_width = rows
        .iter()
        .filter_map(|r| attr_str(r, "name"))
        .map(str::len)
        .max()
        .unwrap_or(4)
        .max(4);

    println!("{:<36}  {:<name_width$}  ENABLED", "ID", "NAME");
    for row in rows {
        let id = row.get("id").and_then(Value::as_str).unwrap_or("-");
        let name = attr_str(row, "name").unwrap_or("-");
        let enabled = attr_bool(row, "enabled").unwrap_or(false);
        println!("{id:<36}  {name:<name_width$}  {enabled}");
    }

    Ok(())
}

/// `GET /v1/metadata/resources/{id}` — show one resource's attributes.
async fn info(
    client: &Client,
    base: &str,
    api_key: &str,
    id_or_name: &str,
    json: bool,
) -> Result<(), CliError> {
    let id = resolve_id(client, base, api_key, id_or_name).await?;
    let body = send(
        client.get(format!("{base}/v1/metadata/resources/{id}")),
        api_key,
    )
    .await?;

    if json {
        print_json(&body);
        return Ok(());
    }

    let Some(data) = body.get("data") else {
        println!("(empty response)");
        return Ok(());
    };
    println!(
        "id: {}",
        data.get("id").and_then(Value::as_str).unwrap_or("-")
    );
    if let Some(attrs) = data.get("attributes").and_then(Value::as_object) {
        for (key, value) in attrs {
            println!("{key}: {}", render_value(value));
        }
    }
    Ok(())
}

/// `PATCH /v1/metadata/resources/{id}` with `{"enabled": true}`.
async fn enable(
    client: &Client,
    base: &str,
    api_key: &str,
    id_or_name: &str,
    json: bool,
) -> Result<(), CliError> {
    let id = resolve_id(client, base, api_key, id_or_name).await?;
    let body = send(
        client
            .patch(format!("{base}/v1/metadata/resources/{id}"))
            .json(&json!({ "enabled": true })),
        api_key,
    )
    .await?;

    if json {
        print_json(&body);
        return Ok(());
    }

    let name = body
        .get("data")
        .and_then(|d| attr_str(d, "name"))
        .unwrap_or("-");
    println!("Enabled resource {name} ({id})");
    Ok(())
}

/// Resolve a CLI identifier to a resource UUID. A value that already parses as
/// a UUID is used as-is; otherwise it's treated as a name and looked up against
/// the list endpoint (mirroring the server's id-or-name `Resources::find`).
async fn resolve_id(
    client: &Client,
    base: &str,
    api_key: &str,
    id_or_name: &str,
) -> Result<String, CliError> {
    if Uuid::parse_str(id_or_name).is_ok() {
        return Ok(id_or_name.to_owned());
    }

    let body = send(client.get(format!("{base}/v1/metadata/resources")), api_key).await?;
    body.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|r| attr_str(r, "name") == Some(id_or_name))
        .and_then(|r| r.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("no resource named `{id_or_name}`").into())
}

/// Attach the bearer token, send the request, and return the parsed JSON body
/// on success. On a non-2xx status, surface the JSON:API error envelope as a
/// friendly message with a hint for the common auth/setup failures.
async fn send(req: RequestBuilder, api_key: &str) -> Result<Value, CliError> {
    let response = req.bearer_auth(api_key).send().await?;
    let status = response.status();
    // One read serves both paths: the success document or the error envelope.
    // An empty/non-JSON body (e.g. a 204) deserializes to `Value::Null`.
    let body: Value = response.json().await.unwrap_or_default();

    if status.is_success() {
        Ok(body)
    } else {
        Err(format_error(status, &body).into())
    }
}

fn format_error(status: StatusCode, body: &Value) -> String {
    let detail = body
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errs| errs.first())
        .and_then(|e| e.get("detail").or_else(|| e.get("title")))
        .and_then(Value::as_str);

    let hint = match status {
        StatusCode::UNAUTHORIZED => Some("check that --api-key is valid and not expired"),
        StatusCode::FORBIDDEN => Some("this requires an admin-role API key"),
        StatusCode::SERVICE_UNAVAILABLE => Some("the server has not completed setup yet"),
        _ => None,
    };

    match (detail, hint) {
        (Some(d), Some(h)) => format!("request failed ({status}): {d} — {h}"),
        (Some(d), None) => format!("request failed ({status}): {d}"),
        (None, Some(h)) => format!("request failed ({status}): {h}"),
        (None, None) => format!("request failed ({status})"),
    }
}

/// Read `attributes.<key>` as a string from a JSON:API resource object.
fn attr_str<'a>(resource: &'a Value, key: &str) -> Option<&'a str> {
    resource
        .get("attributes")
        .and_then(|a| a.get(key))
        .and_then(Value::as_str)
}

/// Read `attributes.<key>` as a bool from a JSON:API resource object.
fn attr_bool(resource: &Value, key: &str) -> Option<bool> {
    resource
        .get("attributes")
        .and_then(|a| a.get(key))
        .and_then(Value::as_bool)
}

/// Render a JSON scalar for the `info` summary: strings without quotes,
/// everything else via its compact JSON form (`null`, `42`, `true`, …).
fn render_value(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn print_json(body: &Value) {
    match serde_json::to_string_pretty(body) {
        Ok(text) => println!("{text}"),
        Err(_) => println!("{body}"),
    }
}
