//! `charter resources` — manage registry resources and their backing data
//! tables directly against Postgres, without going through the HTTP API.
//!
//! CLI-only, like `charter admin` and `charter service-account`: no HTTP
//! route grants this. `--json` is available on every subcommand so an AI
//! agent driving this from a shell gets structured output instead of columns.

mod errors;
mod json;

use std::sync::Arc;

use db::Database;
use types::Patch;

use crate::output;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter resources create posts --description 'Blog posts'
  charter resources list
  charter resources list --json
  charter resources view posts
  charter resources disable posts
  charter resources delete posts --yes --purge";

/// Manage registry resources and their backing data tables
///
/// A resource is a named collection backed by its own Postgres jsonb table.
/// This talks to Postgres directly, the same way charter admin and charter
/// service-account do, rather than through the HTTP metadata API.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ResourcesArgs {
    /// Print machine-readable JSON on stdout instead of columns
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: ResourcesCommand,
}

#[derive(clap::Subcommand, Debug)]
enum ResourcesCommand {
    /// List every resource
    List,

    /// Show one resource with its fields and permissions
    #[command(alias = "show")]
    View {
        /// Resource id or name
        name: String,
    },

    /// Create a resource and its backing data table
    Create {
        /// Name: a letter or underscore, then letters, digits, or underscores
        name: String,

        /// Optional human description
        #[arg(long)]
        description: Option<String>,

        /// Create it available for reads and writes (the default)
        #[arg(long, conflicts_with = "disabled")]
        enabled: bool,

        /// Create it without making it available yet
        #[arg(long)]
        disabled: bool,

        /// Mark the resource as rejecting writes
        ///
        /// Recorded but not enforced by the server today: nothing checks it
        /// before a write.
        #[arg(long)]
        read_only: bool,

        /// Let requests with no credentials read this resource
        #[arg(long)]
        allow_anonymous: bool,
    },

    /// Make a resource available for reads and writes
    ///
    /// A running server caches resource lookups for 60s, so this takes up to
    /// that long to take effect.
    Enable {
        /// Resource id or name
        name: String,
    },

    /// Stop a resource being read or written through the API
    ///
    /// A running server caches resource lookups for 60s, so this takes up to
    /// that long to take effect.
    Disable {
        /// Resource id or name
        name: String,
    },

    /// Delete a resource; its fields and permissions cascade with it
    ///
    /// Refused without --yes. --purge also drops the data table and every
    /// row in it.
    Delete {
        /// Resource id or name
        name: String,

        /// Confirm the deletion without prompting
        #[arg(long)]
        yes: bool,

        /// Also drop the physical data table and every row in it
        #[arg(long)]
        purge: bool,
    },
}

impl ResourcesArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        // Checked before any DB work, mirroring `migrate.rs`'s `--reset`
        // guard: never prompts, so this is safe for scripts and agents.
        if let ResourcesCommand::Delete { yes, .. } = &self.command
            && !*yes
        {
            return Err(std::io::Error::other(
                "`resources delete` permanently removes the resource's metadata; its fields \
                 and permissions cascade with it. Re-run with `--yes` to confirm.",
            ));
        }

        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;
            // `PgPool` is cheap to clone; `Postgres::new` consumes its copy.
            let manager = db::Manager::new(pool.clone());
            let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool));
            let registry = registry::Resources::new(Arc::clone(&db));
            // `db::Resources` has `find()`, which accepts a UUID or a name;
            // `registry::Resources` doesn't expose it.
            let finder = db::Resources::new(db);

            match &self.command {
                ResourcesCommand::List => handle_list(&registry, self.json).await,

                ResourcesCommand::View { name } => handle_view(&finder, self.json, name).await,

                ResourcesCommand::Create {
                    name,
                    description,
                    enabled,
                    disabled,
                    read_only,
                    allow_anonymous,
                } => {
                    let enabled = if *disabled {
                        Some(false)
                    } else if *enabled {
                        Some(true)
                    } else {
                        None
                    };
                    let input = types::CreateResourceInput {
                        name: name.clone(),
                        description: description.clone(),
                        enabled,
                        read_only: (*read_only).then_some(true),
                        allow_anonymous_access: (*allow_anonymous).then_some(true),
                    };
                    handle_create(&registry, &manager, self.json, input).await
                }

                ResourcesCommand::Enable { name } => {
                    handle_set_enabled(&registry, &finder, self.json, name, true).await
                }

                ResourcesCommand::Disable { name } => {
                    handle_set_enabled(&registry, &finder, self.json, name, false).await
                }

                ResourcesCommand::Delete { name, purge, .. } => {
                    handle_delete(&registry, &finder, &manager, self.json, name, *purge).await
                }
            }
        })
    }
}

async fn handle_list(registry: &registry::Resources, json: bool) -> std::io::Result<()> {
    let rows = registry
        .list()
        .await
        .map_err(errors::render_registry_error)?;

    if json {
        return crate::json::print(&rows);
    }
    if rows.is_empty() {
        output::status(format_args!("No resources."))?;
        return Ok(());
    }
    let table_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            vec![
                row.id.to_string(),
                row.name.clone(),
                state_label(row.enabled).to_owned(),
                access_label(row.read_only).to_owned(),
                audience_label(row.allow_anonymous_access).to_owned(),
            ]
        })
        .collect();
    crate::table::render(&["ID", "NAME", "STATE", "ACCESS", "AUDIENCE"], &table_rows)
}

async fn handle_view(finder: &db::Resources, json: bool, name: &str) -> std::io::Result<()> {
    let found = finder
        .find(name)
        .await
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::Error::other(format!("no resource named `{name}`")))?;

    if json {
        return crate::json::print(&json::ResourceView {
            resource: &found.resource,
            fields: &found.fields,
            permissions: &found.permissions,
        });
    }

    crate::table::key_values(&identity(&found.resource))?;

    let field_rows: Vec<Vec<String>> = found
        .fields
        .iter()
        .map(|f| vec![f.name.clone(), f.field_type.clone()])
        .collect();
    crate::table::section("Fields", &["NAME", "TYPE"], &field_rows, "field", "fields")?;

    let permission_rows: Vec<Vec<String>> = found
        .permissions
        .iter()
        .map(|p| vec![p.role.clone(), p.action.clone()])
        .collect();
    crate::table::section(
        "Permissions",
        &["ROLE", "ACTION"],
        &permission_rows,
        "permission",
        "permissions",
    )?;
    Ok(())
}

async fn handle_create(
    registry: &registry::Resources,
    manager: &db::Manager,
    json: bool,
    input: types::CreateResourceInput,
) -> std::io::Result<()> {
    let row = registry
        .create(input)
        .await
        .map_err(errors::render_registry_error)?;

    // Both take the *resource* name, not the table name `ensure_table`
    // returns: they sanitize internally, and `safe_table_name` is not
    // idempotent — it would prefix a second `_` and target a missing table.
    let table = manager
        .ensure_table(&row.name)
        .await
        .map_err(|e| create_provisioning_error(&row.name, "data table", &e))?;
    manager
        .ensure_data_gin_index(&row.name)
        .await
        .map_err(|e| create_provisioning_error(&row.name, "data index", &e))?;

    note(
        json,
        format_args!(
            "Created resource `{}` and its data table `{table}`.",
            row.name
        ),
    )?;
    if json {
        crate::json::print(&json::ResourceCreated {
            resource: &row,
            table: &table,
        })
    } else {
        crate::table::record_or_id(&identity(&row), &row.id.to_string())
    }
}

async fn handle_set_enabled(
    registry: &registry::Resources,
    finder: &db::Resources,
    json: bool,
    name: &str,
    enabled: bool,
) -> std::io::Result<()> {
    let row = require_resource(finder, name).await?;
    let updated = registry
        .update(
            row.id,
            types::UpdateResourceInput {
                description: Patch::Unchanged,
                enabled: Some(enabled),
                read_only: None,
                allow_anonymous_access: None,
            },
        )
        .await
        .map_err(errors::render_registry_error)?
        .ok_or_else(|| std::io::Error::other(format!("no resource named `{name}`")))?;

    let verb = if enabled { "Enabled" } else { "Disabled" };
    note(
        json,
        format_args!(
            "{verb} `{name}`. A running server caches resource lookups for 60s, so this may \
             take that long to take effect."
        ),
    )?;
    if json {
        crate::json::print(&updated)?;
    } else {
        crate::table::record_if_tty(&identity(&updated))?;
    }
    Ok(())
}

async fn handle_delete(
    registry: &registry::Resources,
    finder: &db::Resources,
    manager: &db::Manager,
    json: bool,
    name: &str,
    purge: bool,
) -> std::io::Result<()> {
    let row = require_resource(finder, name).await?;
    let deleted = registry
        .delete(row.id)
        .await
        .map_err(errors::render_registry_error)?;
    if !deleted {
        return Err(std::io::Error::other(format!(
            "resource `{name}` was deleted by something else while this command ran"
        )));
    }

    if purge {
        manager.drop_table(&row.name).await.map_err(|e| {
            std::io::Error::other(format!(
                "deleted resource `{}` but failed to drop its data table: {e}. Its metadata is \
                 gone but the table may still exist with all of its rows; drop it by hand.",
                row.name
            ))
        })?;
    }

    note(
        json,
        format_args!(
            "Deleted `{name}`{}.",
            if purge {
                " and purged its data table"
            } else {
                ""
            }
        ),
    )?;
    if json {
        crate::json::print(&json::ResourceDeleted {
            id: row.id,
            name: &row.name,
            purged: purge,
        })?;
    }
    Ok(())
}

/// Resolve `name` (a UUID or a resource name) to its row, turning "no match"
/// into a clear CLI error rather than a silent no-op. Mirrors
/// `service_account.rs`'s `require_account`.
async fn require_resource(finder: &db::Resources, name: &str) -> std::io::Result<db::ResourceRow> {
    finder
        .find(name)
        .await
        .map_err(std::io::Error::other)?
        .map(|found| found.resource)
        .ok_or_else(|| std::io::Error::other(format!("no resource named `{name}`")))
}

/// Build the "created but not provisioned" error for a `create` step
/// (`ensure_table` or `ensure_data_gin_index`) that fails after the metadata
/// row already committed. Not transactional, on purpose, mirroring
/// `config::sync`: a retry of the same command hits the name's unique
/// constraint, so the message names the two ways out instead.
fn create_provisioning_error(name: &str, step: &str, err: &db::Error) -> std::io::Error {
    std::io::Error::other(format!(
        "created resource `{name}` but failed to create its {step}: {err}. The resource is \
         registered but not writable yet. Re-run `charter import` with a config that includes \
         it (both its upsert and its table step are idempotent), or `charter resources delete \
         {name} --yes` and try again."
    ))
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> std::io::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}

/// The label/value pairs describing a resource, shared by every subcommand
/// that renders one.
fn identity(row: &db::ResourceRow) -> Vec<(&'static str, String)> {
    let mut pairs = vec![
        ("id", row.id.to_string()),
        ("name", row.name.clone()),
        ("state", state_label(row.enabled).to_owned()),
        ("access", access_label(row.read_only).to_owned()),
        (
            "audience",
            audience_label(row.allow_anonymous_access).to_owned(),
        ),
    ];
    if let Some(description) = &row.description {
        pairs.push(("description", description.clone()));
    }
    pairs
}

const fn state_label(enabled: bool) -> &'static str {
    if enabled { "enabled" } else { "disabled" }
}

const fn access_label(read_only: bool) -> &'static str {
    if read_only { "read-only" } else { "read-write" }
}

const fn audience_label(allow_anonymous_access: bool) -> &'static str {
    if allow_anonymous_access {
        "anonymous"
    } else {
        "authenticated"
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    /// Standalone parser to exercise flag defaults without the whole
    /// `charter` command tree in the way.
    #[derive(clap::Parser, Debug)]
    struct OnlyResources {
        #[command(flatten)]
        args: ResourcesArgs,
    }

    fn parse(argv: &[&str]) -> ResourcesArgs {
        OnlyResources::try_parse_from(argv).expect("parse").args
    }

    #[test]
    fn the_derive_is_well_formed() {
        <ResourcesArgs as clap::Args>::augment_args(clap::Command::new("resources")).debug_assert();
    }

    #[test]
    fn json_flag_parses_before_the_subcommand() {
        assert!(parse(&["resources", "--json", "list"]).json);
    }

    #[test]
    fn json_flag_parses_after_the_subcommand() {
        assert!(parse(&["resources", "list", "--json"]).json);
    }

    #[test]
    fn enabled_and_disabled_conflict() {
        let err = OnlyResources::try_parse_from([
            "resources",
            "create",
            "posts",
            "--enabled",
            "--disabled",
        ])
        .expect_err("--enabled and --disabled conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn show_alias_resolves_to_view() {
        let args = parse(&["resources", "show", "posts"]);
        assert!(matches!(args.command, ResourcesCommand::View { name } if name == "posts"));
    }

    #[test]
    fn create_requires_its_positional_name() {
        let err =
            OnlyResources::try_parse_from(["resources", "create"]).expect_err("name is required");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn delete_without_yes_still_parses() {
        let args = parse(&["resources", "delete", "posts"]);
        assert!(matches!(
            args.command,
            ResourcesCommand::Delete { yes: false, .. }
        ));
    }

    // Built via `from_value` rather than a struct literal with a `chrono`
    // value: this crate has no direct `chrono` dependency (only `db` does),
    // and `ResourceRow` already derives `Deserialize`, so a JSON fixture
    // round-trips through the real type. Mirrors `json.rs`'s test module.
    fn sample_resource(description: Option<&str>) -> db::ResourceRow {
        serde_json::from_value(serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000000",
            "name": "posts",
            "description": description,
            "enabled": true,
            "read_only": false,
            "allow_anonymous_access": false,
            "created_at": "2026-08-12T03:04:05Z",
            "updated_at": "2026-08-12T03:04:05Z",
        }))
        .unwrap()
    }

    #[test]
    fn identity_orders_pairs_id_name_state_access_audience() {
        let row = sample_resource(None);

        let pairs = identity(&row);

        let labels: Vec<&str> = pairs.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, ["id", "name", "state", "access", "audience"]);
    }

    #[test]
    fn identity_omits_description_when_absent() {
        let row = sample_resource(None);

        let pairs = identity(&row);

        assert!(!pairs.iter().any(|(label, _)| *label == "description"));
    }

    #[test]
    fn identity_includes_description_when_present() {
        let row = sample_resource(Some("Blog posts"));

        let pairs = identity(&row);

        assert_eq!(
            pairs.last(),
            Some(&("description", "Blog posts".to_owned()))
        );
    }
}
