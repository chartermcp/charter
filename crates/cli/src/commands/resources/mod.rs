//! `charter resources` — manage registry resources, their backing data
//! tables, and their bound fields directly against Postgres, without going
//! through the HTTP API.
//!
//! CLI-only, like `charter admin` and `charter service-account`: no HTTP
//! route grants this. `--json` is available on every subcommand so an AI
//! agent driving this from a shell gets structured output instead of columns.

mod errors;
mod json;

use std::io::{BufRead, Write};
use std::sync::Arc;

use crate::prompt::{Confirm, Select};
use kernel::types::Patch;
use serde_json::Value;
use uuid::Uuid;

use super::field_index;
use crate::{interactive, output};

/// Progress prose repeated by every binding mutation: a running server caches
/// a resource's lookup — including its bound fields — for 60s.
const BINDING_CACHE_NOTE: &str = "A running server caches resource lookups — a resource and its \
                                   fields — for 60s, so this may take that long to take effect.";

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter resources create
  charter resources create posts --description 'Blog posts'
  charter resources ls
  charter resources ls --json
  charter resources view posts
  charter resources disable posts
  charter resources fields posts
  charter resources attach posts slug --required --unique
  charter resources update-field posts slug --sortable
  charter resources detach posts slug --yes
  charter resources delete posts --yes";

/// Manage registry resources, their backing data tables, and their bound fields
///
/// A resource is a named collection backed by its own Postgres jsonb table. A
/// field is bound to a resource with `attach`, which layers per-resource
/// rules (`required`, `sortable`, `searchable`, `unique`, …) onto a shared
/// field definition managed by `charter fields`. This talks to Postgres
/// directly, the same way charter admin and charter service-account do,
/// rather than through the HTTP metadata API.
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

    /// Delete a resource; its bindings, permissions, and data table go with it
    ///
    /// Refused without --yes. Irreversible: the physical data table and every
    /// row in it are dropped, so a later resource reusing the name starts empty.
    /// The field *definitions* it used are untouched — they may still be bound
    /// to other resources.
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

    /// List a resource's bound fields (definition ⨝ binding)
    Fields {
        /// Resource id or name
        resource: String,
    },

    /// Bind an existing field definition onto a resource
    ///
    /// The field must already exist — create it first with `charter fields
    /// create`. Omit the resource or field on a terminal and this asks for
    /// whichever is missing. Under `--json`, or when stdin isn't a terminal,
    /// a missing one is an error instead.
    Attach {
        /// Resource id or name; omit it to be prompted
        resource: Option<String>,

        /// Field id or name; omit it to be prompted
        field: Option<String>,

        /// Reject writes that omit this field (the default is optional)
        #[arg(long, conflicts_with = "optional")]
        required: bool,

        /// Allow writes that omit this field (the default)
        #[arg(long)]
        optional: bool,

        /// Provision a btree index so this field can be sorted on
        #[arg(long, conflicts_with = "not_sortable")]
        sortable: bool,

        /// Leave this field unsortable (the default)
        #[arg(long)]
        not_sortable: bool,

        /// Mark this field as usable in text search
        #[arg(long, conflicts_with = "not_searchable")]
        searchable: bool,

        /// Leave this field out of text search (the default)
        #[arg(long)]
        not_searchable: bool,

        /// Provision a unique btree index enforcing distinct values
        #[arg(long, conflicts_with = "not_unique")]
        unique: bool,

        /// Allow duplicate values (the default)
        #[arg(long)]
        not_unique: bool,

        /// Default value, as a JSON scalar, array, or object
        #[arg(long, value_parser = crate::flags::json_value)]
        default_value: Option<Value>,

        /// Validation rules, as a JSON array
        #[arg(long, value_parser = crate::flags::json_array)]
        validations: Option<Value>,

        /// Generation rule for a computed field, as a JSON object; its
        /// `source_field` must name another field already bound to this
        /// resource
        #[arg(long, value_parser = crate::flags::json_value)]
        generated_from: Option<Value>,
    },

    /// Update a resource's rules for an already-bound field
    UpdateField {
        /// Resource id or name; omit it to be prompted
        resource: Option<String>,

        /// Field id or name; omit it to be prompted
        field: Option<String>,

        /// Reject writes that omit this field
        #[arg(long, conflicts_with = "optional")]
        required: bool,

        /// Allow writes that omit this field
        #[arg(long)]
        optional: bool,

        /// Provision a btree index so this field can be sorted on
        #[arg(long, conflicts_with = "not_sortable")]
        sortable: bool,

        /// Drop this field's sortable index, if it has one
        #[arg(long)]
        not_sortable: bool,

        /// Mark this field as usable in text search
        #[arg(long, conflicts_with = "not_searchable")]
        searchable: bool,

        /// Leave this field out of text search
        #[arg(long)]
        not_searchable: bool,

        /// Provision a unique btree index enforcing distinct values
        #[arg(long, conflicts_with = "not_unique")]
        unique: bool,

        /// Drop uniqueness, allowing duplicate values
        #[arg(long)]
        not_unique: bool,

        /// Set the default value, as a JSON scalar, array, or object
        #[arg(long, value_parser = crate::flags::json_value)]
        default_value: Option<Value>,

        /// Set the validation rules, as a JSON array
        #[arg(long, value_parser = crate::flags::json_array)]
        validations: Option<Value>,

        /// Set the generation rule for a computed field, as a JSON object
        #[arg(long, value_parser = crate::flags::json_value, conflicts_with = "clear_generated_from")]
        generated_from: Option<Value>,

        /// Clear the generation rule back to none
        #[arg(long)]
        clear_generated_from: bool,
    },

    /// Detach a field from a resource
    ///
    /// Refused without --yes. The field *definition* is untouched — this only
    /// removes this resource's binding to it, along with the resource's own
    /// per-field data index, if it had one.
    Detach {
        /// Resource id or name; omit it to be prompted
        resource: Option<String>,

        /// Field id or name; omit it to be prompted
        field: Option<String>,

        /// Confirm the detach without prompting
        #[arg(long)]
        yes: bool,

        /// Accepted for compatibility; detaching always drops the data index now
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
                "`resources delete` permanently removes the resource's metadata; its bindings \
                 and permissions cascade with it",
            )
            .with_step("Re-run with `--yes` to confirm."));
        }
        if let ResourcesCommand::Detach { yes, .. } = &self.command
            && !*yes
        {
            return Err(crate::CliError::new(
                crate::Code::ArgsConfirmationRequired,
                "`resources detach` permanently removes the resource's rules for this field",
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
        if !interactive::available(ctx.json)
            && let Some(arg) = self.command.missing_binding_arg()
        {
            return Err(interactive::missing(arg, ctx.json));
        }

        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(self.dispatch(ctx, database_url))
    }

    /// The connected part of `run`, split out so clippy's line-count limit
    /// counts the pre-flight guards and the dispatch separately.
    async fn dispatch(&self, ctx: &crate::Ctx, database_url: String) -> crate::Result<()> {
        let options = kernel::db::ConnectOptions::new(database_url);
        let pool = kernel::db::connect(&options)
            .await
            .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
        let manager = kernel::db::schema_manager(&pool);
        let db = kernel::db::database_for_pool(&pool, otel::noop());
        let activity = crate::audit::for_pool(&pool, self.command.audit_id());
        let registry =
            kernel::registry::Resources::new(Arc::clone(&db)).with_activity(activity.clone());
        let bindings =
            kernel::registry::ResourceFields::new(Arc::clone(&db)).with_activity(activity);
        let fields_finder = kernel::db::Fields::new(Arc::clone(&db));
        // `kernel::db::Resources` has `find()`, which accepts a UUID or a name;
        // `kernel::registry::Resources` doesn't expose it.
        let finder = kernel::db::Resources::new(db);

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
                handle_create(&registry, manager.as_ref(), ctx.json, input).await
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

            ResourcesCommand::Fields { resource } => {
                handle_fields(&finder, ctx.json, resource).await
            }

            ResourcesCommand::Attach {
                resource,
                field,
                required,
                optional,
                sortable,
                not_sortable,
                searchable,
                not_searchable,
                unique,
                not_unique,
                default_value,
                validations,
                generated_from,
            } => {
                let (resource_row, field_value) =
                    resolve_attach_target(resource.clone(), field.clone(), &finder, &fields_finder)
                        .await?;
                let input = kernel::types::AttachFieldInput {
                    field: field_value,
                    required: field_index::optional_bool(*required, *optional),
                    sortable: field_index::optional_bool(*sortable, *not_sortable),
                    searchable: field_index::optional_bool(*searchable, *not_searchable),
                    unique: field_index::optional_bool(*unique, *not_unique),
                    default_value: default_value.clone(),
                    validations: array_items(validations.as_ref()),
                    generated_from: generated_from.clone(),
                };
                handle_attach(&bindings, ctx.json, resource_row, input).await
            }

            ResourcesCommand::UpdateField {
                resource,
                field,
                required,
                optional,
                sortable,
                not_sortable,
                searchable,
                not_searchable,
                unique,
                not_unique,
                default_value,
                validations,
                generated_from,
                clear_generated_from,
            } => {
                let (found, field_value) =
                    resolve_bound_target(resource.clone(), field.clone(), &finder).await?;
                let target = match_binding(&found, &field_value)?;
                let input = kernel::types::UpdateResourceFieldInput {
                    required: field_index::optional_bool(*required, *optional),
                    sortable: field_index::optional_bool(*sortable, *not_sortable),
                    searchable: field_index::optional_bool(*searchable, *not_searchable),
                    unique: field_index::optional_bool(*unique, *not_unique),
                    default_value: default_value.clone(),
                    validations: array_items(validations.as_ref()),
                    generated_from: field_index::patch_value(
                        generated_from.clone(),
                        *clear_generated_from,
                    ),
                };
                handle_update_field(&bindings, ctx.json, found, target, input).await
            }

            ResourcesCommand::Detach {
                resource, field, ..
            } => {
                let (found, field_value) =
                    resolve_bound_target(resource.clone(), field.clone(), &finder).await?;
                let target = match_binding(&found, &field_value)?;
                handle_detach(&bindings, ctx.json, found, target).await
            }
        }
    }
}

impl ResourcesCommand {
    /// Ledger subject id for this invocation. Reads never append.
    const fn audit_id(&self) -> &'static str {
        match self {
            Self::List => "resources ls",
            Self::View { .. } => "resources view",
            Self::Create { .. } => "resources create",
            Self::Enable { .. } => "resources enable",
            Self::Disable { .. } => "resources disable",
            Self::Delete { .. } => "resources delete",
            Self::Fields { .. } => "resources fields",
            Self::Attach { .. } => "resources attach",
            Self::UpdateField { .. } => "resources update-field",
            Self::Detach { .. } => "resources detach",
        }
    }

    /// The first `attach`/`update-field`/`detach` argument that's missing, for
    /// the pre-flight guard. `None` for every other subcommand, and once both
    /// `resource` and `field` are given.
    const fn missing_binding_arg(&self) -> Option<&'static str> {
        let (resource, field) = match self {
            Self::Attach {
                resource, field, ..
            }
            | Self::UpdateField {
                resource, field, ..
            }
            | Self::Detach {
                resource, field, ..
            } => (resource, field),
            Self::List
            | Self::View { .. }
            | Self::Create { .. }
            | Self::Enable { .. }
            | Self::Disable { .. }
            | Self::Delete { .. }
            | Self::Fields { .. } => return None,
        };
        if resource.is_none() {
            Some("RESOURCE")
        } else if field.is_none() {
            Some("FIELD")
        } else {
            None
        }
    }
}

async fn handle_list(registry: &kernel::registry::Resources, json: bool) -> crate::Result<()> {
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

async fn handle_view(finder: &kernel::db::Resources, json: bool, name: &str) -> crate::Result<()> {
    let found = require_resource_with_relations(finder, name).await?;

    if json {
        return crate::json::print(&json::ResourceView {
            resource: &found.resource,
            fields: &found.fields,
            permissions: &found.permissions,
        });
    }

    crate::table::key_values(&identity(&found.resource))?;

    let field_rows: Vec<Vec<String>> = found.fields.iter().map(binding_row_cells).collect();
    crate::table::section(
        "Fields",
        &[
            "NAME",
            "TYPE",
            "REQUIRED",
            "SORTABLE",
            "SEARCHABLE",
            "UNIQUE",
        ],
        &field_rows,
        "field",
        "fields",
    )?;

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

async fn handle_fields(
    finder: &kernel::db::Resources,
    json: bool,
    resource: &str,
) -> crate::Result<()> {
    let found = require_resource_with_relations(finder, resource).await?;

    if json {
        return crate::json::print(&found.fields);
    }
    if found.fields.is_empty() {
        output::status(format_args!("No fields bound to `{resource}`."))?;
        return Ok(());
    }
    let table_rows: Vec<Vec<String>> = found.fields.iter().map(binding_row_cells).collect();
    crate::table::render(
        &[
            "NAME",
            "TYPE",
            "REQUIRED",
            "SORTABLE",
            "SEARCHABLE",
            "UNIQUE",
        ],
        &table_rows,
    )
}

/// `resources fields`/`resources view`'s field-table row, shared so the two
/// listings read identically.
fn binding_row_cells(row: &kernel::db::ResourceField) -> Vec<String> {
    vec![
        row.name.clone(),
        row.field_type.clone(),
        flag_label(row.required).to_owned(),
        flag_label(row.sortable).to_owned(),
        flag_label(row.searchable).to_owned(),
        flag_label(row.is_unique).to_owned(),
    ]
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
    fn into_input(self, name: String) -> kernel::types::CreateResourceInput {
        kernel::types::CreateResourceInput {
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
) -> crate::Result<kernel::types::CreateResourceInput> {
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

    Ok(kernel::types::CreateResourceInput {
        name,
        description,
        enabled: Some(enabled),
        read_only: read_only.then_some(true),
        allow_anonymous_access: allow_anonymous.then_some(true),
    })
}

async fn handle_create(
    registry: &kernel::registry::Resources,
    manager: &dyn kernel::db::SchemaManager,
    json: bool,
    input: kernel::types::CreateResourceInput,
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
    registry: &kernel::registry::Resources,
    finder: &kernel::db::Resources,
    json: bool,
    name: &str,
    enabled: bool,
) -> crate::Result<()> {
    let row = require_resource(finder, name).await?;
    let updated = registry
        .update(
            row.id,
            kernel::types::UpdateResourceInput {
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
    registry: &kernel::registry::Resources,
    finder: &kernel::db::Resources,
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

async fn handle_attach(
    bindings: &kernel::registry::ResourceFields,
    json: bool,
    resource_row: kernel::db::ResourceRow,
    input: kernel::types::AttachFieldInput,
) -> crate::Result<()> {
    let row = bindings
        .attach(&resource_row.id.to_string(), input)
        .await
        .map_err(|e| errors::render_binding_error(e, &resource_row.name))?;

    let index = field_index::needs_index(row.sortable, row.is_unique, &row.field_type)
        .then(|| kernel::db::Manager::data_key_index_name(&resource_row.name, &row.name));

    note(
        json,
        format_args!(
            "Attached field `{}` to resource `{}`{}. {BINDING_CACHE_NOTE}",
            row.name,
            resource_row.name,
            field_index::index_note(index.as_deref()),
        ),
    )?;
    if json {
        crate::json::print(&json::BindingAttached {
            binding: &row,
            index: index.as_deref(),
        })
    } else {
        crate::table::record_or_id(
            &binding_identity(&row, &resource_row.name),
            &row.id.to_string(),
        )
    }
}

async fn handle_update_field(
    bindings: &kernel::registry::ResourceFields,
    json: bool,
    found: kernel::db::ResourceWithRelations,
    target: kernel::db::ResourceField,
    input: kernel::types::UpdateResourceFieldInput,
) -> crate::Result<()> {
    let resource_name = found.resource.name;
    let updated = bindings
        .update(
            &target.resource_id.to_string(),
            &target.field_id.to_string(),
            input,
        )
        .await
        .map_err(|e| errors::render_binding_error(e, &resource_name))?
        .ok_or_else(|| {
            crate::CliError::new(
                crate::Code::RegistryConcurrentModification,
                format!(
                    "field `{}` on resource `{resource_name}` was detached by something else \
                     while this command ran",
                    target.name
                ),
            )
            .with_step("Re-run the command to see the current state.")
        })?;

    let before = (
        field_index::needs_index(target.sortable, target.is_unique, &target.field_type),
        target.is_unique,
    );
    let after = (
        field_index::needs_index(updated.sortable, updated.is_unique, &updated.field_type),
        updated.is_unique,
    );
    let change = field_index::IndexChange::compute(&resource_name, &target.name, before, after);

    note(
        json,
        format_args!(
            "Updated field `{}` on resource `{resource_name}`{}. {BINDING_CACHE_NOTE}",
            target.name,
            change.note(),
        ),
    )?;
    if json {
        crate::json::print(&json::BindingUpdated {
            binding: &updated,
            index: change.name(),
        })?;
    } else {
        crate::table::record_if_tty(&binding_identity(&updated, &resource_name))?;
    }
    Ok(())
}

async fn handle_detach(
    bindings: &kernel::registry::ResourceFields,
    json: bool,
    found: kernel::db::ResourceWithRelations,
    target: kernel::db::ResourceField,
) -> crate::Result<()> {
    let resource_name = found.resource.name;
    let detached = bindings
        .detach(
            &target.resource_id.to_string(),
            &target.field_id.to_string(),
        )
        .await
        .map_err(|e| errors::render_binding_error(e, &resource_name))?;
    if !detached {
        return Err(crate::CliError::new(
            crate::Code::RegistryConcurrentModification,
            format!(
                "field `{}` on resource `{resource_name}` was already detached while this \
                 command ran",
                target.name
            ),
        )
        .with_step("Re-run the command to see the current state."));
    }

    let had_index = field_index::needs_index(target.sortable, target.is_unique, &target.field_type);
    note(
        json,
        format_args!(
            "Detached field `{}` from resource `{resource_name}`{}. {BINDING_CACHE_NOTE}",
            target.name,
            if had_index {
                " and dropped its data index"
            } else {
                ""
            },
        ),
    )?;
    if json {
        crate::json::print(&json::BindingDetached {
            field_id: target.field_id,
            name: &target.name,
            resource: &resource_name,
            index_dropped: had_index,
        })?;
    }
    Ok(())
}

/// Resolve `name` (a UUID or a resource name) to its row, turning "no match"
/// into a clear CLI error rather than a silent no-op. Mirrors `keys.rs`'s
/// `require_user`.
async fn require_resource(
    finder: &kernel::db::Resources,
    name: &str,
) -> crate::Result<kernel::db::ResourceRow> {
    Ok(require_resource_with_relations(finder, name)
        .await?
        .resource)
}

/// Resolve `name` to its row together with its bindings and permissions.
async fn require_resource_with_relations(
    finder: &kernel::db::Resources,
    name: &str,
) -> crate::Result<kernel::db::ResourceWithRelations> {
    finder
        .find(name)
        .await
        .map_err(crate::CliError::from)?
        .ok_or_else(|| {
            crate::CliError::not_found(
                format!("no resource named `{name}`"),
                "charter resources ls",
            )
        })
}

/// Existing resource names, for a wizard's resource menu. A lookup failure is
/// not fatal: fall back to typing a name and let the resolve step report the
/// real problem.
async fn resource_names(finder: &kernel::db::Resources) -> crate::Result<Vec<String>> {
    Ok(finder
        .list()
        .await
        .map(|rows| rows.into_iter().map(|row| row.name).collect())
        .unwrap_or_default())
}

/// Ask a select-from-list question, falling back to a typed answer when
/// `choices` is empty.
fn prompt_pick(
    label: &str,
    choices: Vec<String>,
    menus: interactive::Menus,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<String> {
    if choices.is_empty() {
        return interactive::ask(interactive::identifier(label), reader, writer);
    }
    interactive::select(
        Select::new(label, choices).default(0),
        menus,
        reader,
        writer,
    )
}

/// Resolve `attach`'s resource and field, prompting for whichever is missing
/// on a terminal — the pre-flight guard in `run()` already ruled out getting
/// here with a missing one and no way to ask. The field menu offers every
/// field definition, since attach is how a definition becomes usable on a
/// resource.
async fn resolve_attach_target(
    resource: Option<String>,
    field: Option<String>,
    finder: &kernel::db::Resources,
    fields_finder: &kernel::db::Fields,
) -> crate::Result<(kernel::db::ResourceRow, String)> {
    let menus = interactive::Menus::detect();

    let resource_name = if let Some(r) = resource {
        r
    } else {
        // Awaited *before* the streams are locked: a lock held across an
        // `.await` would make this function's future `!Send`.
        let choices = resource_names(finder).await?;
        let (mut reader, mut writer) = interactive::streams();
        prompt_pick("Resource", choices, menus, &mut reader, &mut writer)?
    };
    let resource_row = require_resource(finder, &resource_name).await?;

    let field_value = if let Some(f) = field {
        f
    } else {
        let choices = fields_finder
            .list()
            .await
            .map(|rows| rows.into_iter().map(|row| row.name).collect())
            .unwrap_or_default();
        let (mut reader, mut writer) = interactive::streams();
        prompt_pick("Field", choices, menus, &mut reader, &mut writer)?
    };

    Ok((resource_row, field_value))
}

/// Resolve `update-field`/`detach`'s resource and field, prompting for
/// whichever is missing on a terminal — same pre-flight guarantee as
/// [`resolve_attach_target`]. The field menu offers only the resource's
/// already-bound fields, since both operate on an existing binding.
async fn resolve_bound_target(
    resource: Option<String>,
    field: Option<String>,
    finder: &kernel::db::Resources,
) -> crate::Result<(kernel::db::ResourceWithRelations, String)> {
    let menus = interactive::Menus::detect();

    let resource_name = if let Some(r) = resource {
        r
    } else {
        // Awaited *before* the streams are locked: a lock held across an
        // `.await` would make this function's future `!Send`.
        let choices = resource_names(finder).await?;
        let (mut reader, mut writer) = interactive::streams();
        prompt_pick("Resource", choices, menus, &mut reader, &mut writer)?
    };
    let found = require_resource_with_relations(finder, &resource_name).await?;

    let field_value = if let Some(f) = field {
        f
    } else {
        let choices = found.fields.iter().map(|f| f.name.clone()).collect();
        let (mut reader, mut writer) = interactive::streams();
        prompt_pick("Field", choices, menus, &mut reader, &mut writer)?
    };

    Ok((found, field_value))
}

/// Match `field` (a definition id or name) against `found`'s current
/// bindings, turning "not bound here" into a clear CLI error.
fn match_binding(
    found: &kernel::db::ResourceWithRelations,
    field: &str,
) -> crate::Result<kernel::db::ResourceField> {
    let matched = Uuid::parse_str(field).map_or_else(
        |_| found.fields.iter().find(|f| f.name == field),
        |id| found.fields.iter().find(|f| f.field_id == id),
    );
    matched.cloned().ok_or_else(|| {
        crate::CliError::not_found(
            format!(
                "resource `{}` has no field bound named `{field}`",
                found.resource.name
            ),
            &format!("charter resources fields {}", found.resource.name),
        )
    })
}

/// Unwrap a `--validations` value into the element list the input type wants.
/// `crate::flags::json_array` already rejected anything that isn't an array,
/// so a non-array here can only mean the flag was absent.
fn array_items(value: Option<&Value>) -> Option<Vec<Value>> {
    value.and_then(Value::as_array).cloned()
}

/// Build the "created but not provisioned" error for a `create` step
/// (`ensure_table` or `ensure_data_gin_index`) that fails after the metadata
/// row already committed. Not transactional, on purpose, mirroring
/// `kernel::registry_config::sync`: a retry of the same command hits the name's unique
/// constraint, so the message names the two ways out instead.
fn create_provisioning_error(name: &str, step: &str, err: &kernel::db::Error) -> crate::CliError {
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
fn identity(row: &kernel::db::ResourceRow) -> Vec<(&'static str, String)> {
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

/// The label/value pairs describing a resource↔field binding, shared by every
/// subcommand that renders one. `resource_name` is the caller's
/// already-resolved resource name, shown in place of the row's raw
/// `resource_id` uuid.
fn binding_identity(
    row: &kernel::db::ResourceField,
    resource_name: &str,
) -> Vec<(&'static str, String)> {
    let mut pairs = vec![
        ("id", row.id.to_string()),
        ("resource", resource_name.to_owned()),
        ("field", row.name.clone()),
        ("type", row.field_type.clone()),
        ("required", flag_label(row.required).to_owned()),
        ("sortable", flag_label(row.sortable).to_owned()),
        ("searchable", flag_label(row.searchable).to_owned()),
        ("unique", flag_label(row.is_unique).to_owned()),
    ];
    if let Some(v) = &row.display_name {
        pairs.push(("display_name", v.clone()));
    }
    if let Some(v) = &row.description {
        pairs.push(("description", v.clone()));
    }
    if let Some(v) = &row.content_type {
        pairs.push(("content_type", v.clone()));
    }
    if let Some(v) = &row.default_value {
        pairs.push(("default_value", v.to_string()));
    }
    if let Some(v) = &row.enum_values {
        pairs.push(("enum_values", field_index::render_enum_values(v)));
    }
    if let Some(v) = &row.validations {
        pairs.push(("validations", v.to_string()));
    }
    if let Some(v) = &row.generated_from {
        pairs.push(("generated_from", v.to_string()));
    }
    if let Some(v) = &row.relations {
        pairs.push(("relations", v.to_string()));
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

/// `resources` labels its flags with a category and a value (`state:
/// enabled`), but every binding flag is already a predicate, so repeating it
/// would read `required: required` / `required: optional`. A plain yes/no
/// also keeps the field table narrow.
const fn flag_label(set: bool) -> &'static str {
    if set { "yes" } else { "no" }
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

    #[test]
    fn fields_requires_the_resource_positional() {
        let args = parse(&["resources", "fields", "posts"]);
        assert!(matches!(
            args.command,
            ResourcesCommand::Fields { resource } if resource == "posts"
        ));
    }

    #[test]
    fn attach_parses_bare_so_resource_and_field_can_be_prompted_for() {
        let args = parse(&["resources", "attach"]);
        assert!(matches!(
            args.command,
            ResourcesCommand::Attach {
                resource: None,
                field: None,
                ..
            }
        ));
    }

    #[test]
    fn attach_required_and_optional_conflict() {
        let err = OnlyResources::try_parse_from([
            "resources",
            "attach",
            "posts",
            "slug",
            "--required",
            "--optional",
        ])
        .expect_err("--required and --optional conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn attach_sortable_and_not_sortable_conflict() {
        let err = OnlyResources::try_parse_from([
            "resources",
            "attach",
            "posts",
            "slug",
            "--sortable",
            "--not-sortable",
        ])
        .expect_err("--sortable and --not-sortable conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn attach_searchable_and_not_searchable_conflict() {
        let err = OnlyResources::try_parse_from([
            "resources",
            "attach",
            "posts",
            "slug",
            "--searchable",
            "--not-searchable",
        ])
        .expect_err("--searchable and --not-searchable conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn attach_unique_and_not_unique_conflict() {
        let err = OnlyResources::try_parse_from([
            "resources",
            "attach",
            "posts",
            "slug",
            "--unique",
            "--not-unique",
        ])
        .expect_err("--unique and --not-unique conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn attach_parses_every_flag_together() {
        let args = parse(&[
            "resources",
            "attach",
            "posts",
            "slug",
            "--required",
            "--sortable",
            "--searchable",
            "--unique",
            "--default-value",
            "\"x\"",
            "--validations",
            r#"[{"rule":"min_length","value":3}]"#,
            "--generated-from",
            r#"{"source_field":"title"}"#,
        ]);
        let ResourcesCommand::Attach {
            resource,
            field,
            required,
            sortable,
            searchable,
            unique,
            default_value,
            validations,
            generated_from,
            ..
        } = args.command
        else {
            panic!("expected Attach");
        };
        assert_eq!(resource.as_deref(), Some("posts"));
        assert_eq!(field.as_deref(), Some("slug"));
        assert!(required && sortable && searchable && unique);
        assert_eq!(default_value, Some(serde_json::json!("x")));
        assert_eq!(
            validations,
            Some(serde_json::json!([{"rule": "min_length", "value": 3}]))
        );
        assert_eq!(
            generated_from,
            Some(serde_json::json!({"source_field": "title"}))
        );
    }

    #[test]
    fn update_field_generated_from_and_clear_generated_from_conflict() {
        let err = OnlyResources::try_parse_from([
            "resources",
            "update-field",
            "posts",
            "slug",
            "--generated-from",
            "{}",
            "--clear-generated-from",
        ])
        .expect_err("--generated-from and --clear-generated-from conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn detach_requires_yes_to_run_but_still_parses_without_it() {
        let args = parse(&["resources", "detach", "posts", "slug"]);
        assert!(matches!(
            args.command,
            ResourcesCommand::Detach { yes: false, .. }
        ));
    }

    #[test]
    fn missing_binding_arg_names_resource_first_then_field() {
        assert_eq!(
            ResourcesCommand::Attach {
                resource: None,
                field: None,
                required: false,
                optional: false,
                sortable: false,
                not_sortable: false,
                searchable: false,
                not_searchable: false,
                unique: false,
                not_unique: false,
                default_value: None,
                validations: None,
                generated_from: None,
            }
            .missing_binding_arg(),
            Some("RESOURCE")
        );
        assert_eq!(
            ResourcesCommand::Attach {
                resource: Some("posts".to_owned()),
                field: None,
                required: false,
                optional: false,
                sortable: false,
                not_sortable: false,
                searchable: false,
                not_searchable: false,
                unique: false,
                not_unique: false,
                default_value: None,
                validations: None,
                generated_from: None,
            }
            .missing_binding_arg(),
            Some("FIELD")
        );
    }

    #[test]
    fn missing_binding_arg_is_none_once_both_are_given() {
        assert_eq!(
            ResourcesCommand::Detach {
                resource: Some("posts".to_owned()),
                field: Some("slug".to_owned()),
                yes: false,
                purge: false,
            }
            .missing_binding_arg(),
            None
        );
    }

    #[test]
    fn missing_binding_arg_ignores_other_subcommands() {
        assert_eq!(ResourcesCommand::List.missing_binding_arg(), None);
    }

    #[test]
    fn array_items_extracts_the_array_elements() {
        let value = serde_json::json!([{"rule": "min_length", "value": 3}]);
        assert_eq!(
            array_items(Some(&value)),
            Some(vec![serde_json::json!({"rule": "min_length", "value": 3})])
        );
    }

    #[test]
    fn array_items_is_none_when_the_flag_was_absent() {
        assert_eq!(array_items(None), None);
    }

    // Built via `from_value` rather than a struct literal with a `chrono`
    // value: this crate has no direct `chrono` dependency (only `db` does),
    // and `ResourceRow` already derives `Deserialize`, so a JSON fixture
    // round-trips through the real type. Mirrors `json.rs`'s test module.
    fn sample_resource(description: Option<&str>) -> kernel::db::ResourceRow {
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

    fn sample_binding(name: &str, field_id: &str) -> kernel::db::ResourceField {
        serde_json::from_value(serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000000",
            "field_id": field_id,
            "resource_id": "00000000-0000-0000-0000-000000000000",
            "name": name,
            "field_type": "string",
            "required": true,
            "sortable": false,
            "searchable": true,
            "is_unique": false,
            "display_name": null,
            "description": null,
            "content_type": null,
            "default_value": null,
            "enum_values": null,
            "validations": null,
            "generated_from": null,
            "relations": null,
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

    #[test]
    fn binding_identity_orders_pairs() {
        let row = sample_binding("slug", "11111111-1111-1111-1111-111111111111");

        let pairs = binding_identity(&row, "posts");

        let labels: Vec<&str> = pairs.iter().map(|(label, _)| *label).collect();
        assert_eq!(
            labels,
            [
                "id",
                "resource",
                "field",
                "type",
                "required",
                "sortable",
                "searchable",
                "unique"
            ]
        );
    }

    #[test]
    fn match_binding_matches_by_field_id_or_name() {
        let found = kernel::db::ResourceWithRelations {
            resource: sample_resource(None),
            fields: vec![sample_binding(
                "slug",
                "11111111-1111-1111-1111-111111111111",
            )],
            permissions: Vec::new(),
        };

        assert!(match_binding(&found, "slug").is_ok());
        assert!(match_binding(&found, "11111111-1111-1111-1111-111111111111").is_ok());
        assert!(match_binding(&found, "nope").is_err());
    }

    #[test]
    fn flag_label_reads_as_a_plain_answer_to_its_column() {
        assert_eq!(flag_label(true), "yes");
        assert_eq!(flag_label(false), "no");
    }
}
