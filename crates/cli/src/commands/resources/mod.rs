//! `charter resources` — manage registry resources and their backing data
//! tables directly against Postgres, without going through the HTTP API.
//!
//! CLI-only, like `charter admin` and `charter service-account`: no HTTP
//! route grants this. `--json` is available on every subcommand so an AI
//! agent driving this from a shell gets structured output instead of columns.

mod errors;
mod json;

use std::io::{BufRead, Write};
use std::sync::Arc;

use db::Database;
use prompt::Confirm;
use types::Patch;

use crate::{interactive, output};

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter resources create
  charter resources create posts --description 'Blog posts'
  charter resources ls
  charter resources ls --json
  charter resources view posts
  charter resources disable posts
  charter resources delete posts --yes";

/// Manage registry resources and their backing data tables
///
/// A resource is a named collection backed by its own Postgres jsonb table.
/// This talks to Postgres directly, the same way charter admin and charter
/// service-account do, rather than through the HTTP metadata API.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ResourcesArgs {
    #[command(subcommand)]
    command: ResourcesCommand,
}

#[derive(clap::Subcommand, Debug)]
enum ResourcesCommand {
    /// List every resource
    #[command(name = "ls", alias = "list")]
    List,

    /// Show one resource with its fields and permissions
    #[command(alias = "show")]
    View {
        /// Resource id or name
        name: String,
    },

    /// Create a resource and its backing data table
    ///
    /// Omit the name on a terminal and this asks for every value it wasn't
    /// given. Under `--json`, or when stdin isn't a terminal, a missing name
    /// is an error instead — a script must never be answered by a prompt.
    Create {
        /// Name: a lowercase letter or underscore, then lowercase letters,
        /// digits, or underscores
        ///
        /// Uppercase is refused because the data table's name is lowercased,
        /// so `Posts` and `posts` would share one table. Omit it to be
        /// prompted.
        name: Option<String>,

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
        /// The data plane returns 403 for create, update, delete, and import
        /// even if a matching permission row exists.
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

    /// Delete a resource; its fields, permissions, and data table go with it
    ///
    /// Refused without --yes. Irreversible: the physical data table and every
    /// row in it are dropped, so a later resource reusing the name starts empty.
    Delete {
        /// Resource id or name
        name: String,

        /// Confirm the deletion without prompting
        #[arg(long)]
        yes: bool,

        /// Accepted for compatibility; deleting always drops the data table now
        #[arg(long, hide = true)]
        purge: bool,
    },
}

impl ResourcesArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        // Checked before any DB work, mirroring `migrate.rs`'s `--reset`
        // guard: never prompts, so this is safe for scripts and agents.
        if let ResourcesCommand::Delete { yes, .. } = &self.command
            && !*yes
        {
            return Err(crate::CliError::new(
                crate::Code::ArgsConfirmationRequired,
                "`resources delete` permanently removes the resource's metadata; its fields \
                 and permissions cascade with it",
            )
            .with_step("Re-run with `--yes` to confirm."));
        }

        // Also checked before any DB work: a usage error shouldn't have to wait
        // on a database connection. Only reachable when nothing can be asked —
        // under `--json`, or off a terminal.
        if let ResourcesCommand::Create { name: None, .. } = &self.command
            && !interactive::available(ctx.json)
        {
            return Err(interactive::missing("NAME", ctx.json));
        }

        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
            // `PgPool` is cheap to clone; `Postgres::new` consumes its copy.
            let manager = db::Manager::new(pool.clone());
            let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool));
            let registry = registry::Resources::new(Arc::clone(&db));
            // `db::Resources` has `find()`, which accepts a UUID or a name;
            // `registry::Resources` doesn't expose it.
            let finder = db::Resources::new(db);

            match &self.command {
                ResourcesCommand::List => handle_list(&registry, ctx.json).await,

                ResourcesCommand::View { name } => handle_view(&finder, ctx.json, name).await,

                ResourcesCommand::Create {
                    name,
                    description,
                    enabled,
                    disabled,
                    read_only,
                    allow_anonymous,
                } => {
                    let flags = CreateFlags {
                        description: description.as_deref(),
                        enabled: tri_state(*enabled, *disabled),
                        read_only: *read_only,
                        allow_anonymous: *allow_anonymous,
                    };
                    let input = match name {
                        Some(name) => flags.into_input(name.clone()),
                        None if interactive::available(ctx.json) => {
                            let (mut reader, mut writer) = interactive::streams();
                            prompt_create(&flags, &mut reader, &mut writer)?
                        }
                        None => return Err(interactive::missing("NAME", ctx.json)),
                    };
                    handle_create(&registry, &manager, ctx.json, input).await
                }

                ResourcesCommand::Enable { name } => {
                    handle_set_enabled(&registry, &finder, ctx.json, name, true).await
                }

                ResourcesCommand::Disable { name } => {
                    handle_set_enabled(&registry, &finder, ctx.json, name, false).await
                }

                ResourcesCommand::Delete { name, .. } => {
                    handle_delete(&registry, &finder, ctx.json, name).await
                }
            }
        })
    }
}

async fn handle_list(registry: &registry::Resources, json: bool) -> crate::Result<()> {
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

async fn handle_view(finder: &db::Resources, json: bool, name: &str) -> crate::Result<()> {
    let found = finder
        .find(name)
        .await
        .map_err(crate::CliError::from)?
        .ok_or_else(|| {
            crate::CliError::not_found(
                format!("no resource named `{name}`"),
                "charter resources ls",
            )
        })?;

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

/// The `create` flags other than the name, as parsed. Shared by the
/// fully-specified path and the wizard, which uses them as its defaults.
struct CreateFlags<'a> {
    description: Option<&'a str>,
    enabled: Option<bool>,
    read_only: bool,
    allow_anonymous: bool,
}

impl CreateFlags<'_> {
    fn into_input(self, name: String) -> types::CreateResourceInput {
        types::CreateResourceInput {
            name,
            description: self.description.map(str::to_owned),
            enabled: self.enabled,
            read_only: self.read_only.then_some(true),
            allow_anonymous_access: self.allow_anonymous.then_some(true),
        }
    }
}

/// `--enabled`/`--disabled` collapse to "leave it to the registry default"
/// when neither is given. Clap already rejects both together.
const fn tri_state(enabled: bool, disabled: bool) -> Option<bool> {
    if disabled {
        Some(false)
    } else if enabled {
        Some(true)
    } else {
        None
    }
}

/// Ask for everything the command line didn't supply.
///
/// A value already given is used as-is rather than asked about again, so
/// `charter resources create --read-only` only asks for the rest.
fn prompt_create(
    flags: &CreateFlags<'_>,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<types::CreateResourceInput> {
    let name = interactive::ask(interactive::resource_name("Resource name"), reader, writer)?;

    let description = match flags.description {
        Some(given) => Some(given.to_owned()),
        None => interactive::optional_text("Description", reader, writer)?,
    };

    let enabled = match flags.enabled {
        Some(given) => given,
        None => interactive::confirm(
            Confirm::new("Available for reads and writes?").default(true),
            reader,
            writer,
        )?,
    };

    let read_only = flags.read_only
        || interactive::confirm(
            Confirm::new("Reject writes (read-only)?").default(false),
            reader,
            writer,
        )?;

    let allow_anonymous = flags.allow_anonymous
        || interactive::confirm(
            Confirm::new("Let requests with no credentials read it?").default(false),
            reader,
            writer,
        )?;

    Ok(types::CreateResourceInput {
        name,
        description,
        enabled: Some(enabled),
        read_only: read_only.then_some(true),
        allow_anonymous_access: allow_anonymous.then_some(true),
    })
}

async fn handle_create(
    registry: &registry::Resources,
    manager: &db::Manager,
    json: bool,
    input: types::CreateResourceInput,
) -> crate::Result<()> {
    let row = registry
        .create(input)
        .await
        .map_err(errors::render_registry_error)?;

    // Both sanitize internally, so they take the *resource* name.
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
) -> crate::Result<()> {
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
        .ok_or_else(|| {
            crate::CliError::not_found(
                format!("no resource named `{name}`"),
                "charter resources ls",
            )
        })?;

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
    json: bool,
    name: &str,
) -> crate::Result<()> {
    let row = require_resource(finder, name).await?;
    let deleted = registry
        .delete(row.id)
        .await
        .map_err(errors::render_registry_error)?;
    if !deleted {
        return Err(crate::CliError::new(
            crate::Code::RegistryConcurrentModification,
            format!("resource `{name}` was deleted by something else while this command ran"),
        )
        .with_step("Re-run the command to see the current state."));
    }

    note(json, format_args!("Deleted `{name}` and its data table."))?;
    if json {
        crate::json::print(&json::ResourceDeleted {
            id: row.id,
            name: &row.name,
            purged: true,
        })?;
    }
    Ok(())
}

/// Resolve `name` (a UUID or a resource name) to its row, turning "no match"
/// into a clear CLI error rather than a silent no-op. Mirrors
/// `service_account.rs`'s `require_account`.
async fn require_resource(finder: &db::Resources, name: &str) -> crate::Result<db::ResourceRow> {
    finder
        .find(name)
        .await
        .map_err(crate::CliError::from)?
        .map(|found| found.resource)
        .ok_or_else(|| {
            crate::CliError::not_found(
                format!("no resource named `{name}`"),
                "charter resources ls",
            )
        })
}

/// Build the "created but not provisioned" error for a `create` step
/// (`ensure_table` or `ensure_data_gin_index`) that fails after the metadata
/// row already committed. Not transactional, on purpose, mirroring
/// `config::sync`: a retry of the same command hits the name's unique
/// constraint, so the message names the two ways out instead.
fn create_provisioning_error(name: &str, step: &str, err: &db::Error) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RegistryProvisioningIncomplete,
        format!("created resource `{name}` but failed to create its {step}"),
    )
    .with_detail(format!(
        "{err}\nThe resource is registered but not writable yet."
    ))
    .with_step(
        "Re-run `charter import config` with a config that includes it — both its upsert \
         and its table step are idempotent.",
    )
    .with_step(format!(
        "Or run `charter resources delete {name} --yes` and try again."
    ))
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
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
    use std::io::Cursor;

    use clap::Parser;

    use super::*;

    fn input(text: &str) -> Cursor<Vec<u8>> {
        Cursor::new(text.as_bytes().to_vec())
    }

    /// Nothing given on the command line, so every question gets asked.
    fn no_flags() -> CreateFlags<'static> {
        CreateFlags {
            description: None,
            enabled: None,
            read_only: false,
            allow_anonymous: false,
        }
    }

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
    fn ls_is_the_canonical_name_for_list() {
        assert!(matches!(
            parse(&["resources", "ls"]).command,
            ResourcesCommand::List
        ));
    }

    #[test]
    fn list_still_works_as_an_alias_for_ls() {
        assert!(matches!(
            parse(&["resources", "list"]).command,
            ResourcesCommand::List
        ));
    }

    #[test]
    fn show_alias_resolves_to_view() {
        let args = parse(&["resources", "show", "posts"]);
        assert!(matches!(args.command, ResourcesCommand::View { name } if name == "posts"));
    }

    #[test]
    fn create_parses_without_a_name_so_it_can_be_prompted_for() {
        let args = parse(&["resources", "create"]);

        assert!(matches!(
            args.command,
            ResourcesCommand::Create { name: None, .. }
        ));
    }

    #[test]
    fn the_wizard_asks_for_every_value_in_order() {
        let mut out = Vec::new();

        let input = prompt_create(
            &no_flags(),
            &mut input("posts\nBlog posts\ny\nn\nn\n"),
            &mut out,
        )
        .unwrap();

        assert_eq!(input.name, "posts");
        assert_eq!(input.description.as_deref(), Some("Blog posts"));
        assert_eq!(input.enabled, Some(true));
        assert_eq!(input.read_only, None);
        assert_eq!(input.allow_anonymous_access, None);
    }

    #[test]
    fn the_wizard_takes_every_default_on_bare_newlines() {
        let mut out = Vec::new();

        let input = prompt_create(&no_flags(), &mut input("posts\n\n\n\n\n"), &mut out).unwrap();

        assert_eq!(input.description, None);
        assert_eq!(input.enabled, Some(true));
        assert_eq!(input.read_only, None);
        assert_eq!(input.allow_anonymous_access, None);
    }

    #[test]
    fn the_wizard_does_not_ask_about_a_flag_that_was_given() {
        let flags = CreateFlags {
            description: Some("Blog posts"),
            enabled: Some(false),
            read_only: true,
            allow_anonymous: true,
        };
        let mut out = Vec::new();

        let created = prompt_create(&flags, &mut input("posts\n"), &mut out).unwrap();

        assert_eq!(created.description.as_deref(), Some("Blog posts"));
        assert_eq!(created.enabled, Some(false));
        assert_eq!(created.read_only, Some(true));
        assert_eq!(created.allow_anonymous_access, Some(true));
        // The name was the only question, so nothing else reached the writer.
        assert_eq!(String::from_utf8(out).unwrap(), "Resource name: ");
    }

    #[test]
    fn the_wizard_reprompts_a_name_postgres_could_not_use() {
        let mut out = Vec::new();

        let created = prompt_create(
            &no_flags(),
            &mut input("blog-posts\nposts\n\n\n\n\n"),
            &mut out,
        )
        .unwrap();

        assert_eq!(created.name, "posts");
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("invalid character"),
            "the rejection should say why"
        );
    }

    #[test]
    fn tri_state_prefers_disabled_and_defaults_to_unset() {
        assert_eq!(tri_state(false, true), Some(false));
        assert_eq!(tri_state(true, false), Some(true));
        assert_eq!(tri_state(false, false), None);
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
