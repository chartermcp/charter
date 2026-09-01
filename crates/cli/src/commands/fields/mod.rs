//! `charter fields` — manage a resource's fields and their per-field data
//! indexes directly against Postgres, without going through the HTTP API.
//!
//! CLI-only, like `charter resources`: no HTTP route grants this. `--json`
//! is available on every subcommand so an AI agent driving this from a shell
//! gets structured output instead of columns.

mod errors;
mod json;

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::Arc;

use db::Database;
use prompt::{Confirm, Select};
use serde_json::Value;
use types::Patch;
use uuid::Uuid;

use crate::{interactive, output};

/// Progress prose repeated by every mutation: a running server caches a
/// resource's lookup — including its fields — for 60s.
const CACHE_NOTE: &str = "A running server caches resource lookups — a resource and its fields \
                           — for 60s, so this may take that long to take effect.";

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter fields create
  charter fields ls posts
  charter fields ls --json
  charter fields view posts title
  charter fields create posts slug --type string --required --unique
  charter fields update posts slug --sortable
  charter fields delete posts slug --yes --purge";

/// Manage a resource's fields and their per-field data indexes
///
/// A field is a column-like entry in a resource's jsonb `data`; some field
/// shapes (unique, sortable, or `relation`) also provision a physical btree
/// index on the resource's data table. This talks to Postgres directly, the
/// same way `charter resources` does, rather than through the HTTP metadata
/// API.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct FieldsArgs {
    #[command(subcommand)]
    command: FieldsCommand,
}

#[derive(clap::Subcommand, Debug)]
enum FieldsCommand {
    /// List fields, optionally scoped to one resource
    #[command(name = "ls", alias = "list")]
    List {
        /// Resource id or name; omit to list every field across every resource
        resource: Option<String>,
    },

    /// Show one field
    #[command(alias = "show")]
    View {
        /// Resource id or name
        resource: String,

        /// Field id or name
        field: String,
    },

    /// Create a field on a resource
    ///
    /// Nothing backfills the new key into existing rows: a row written
    /// before this field existed simply has no `data` entry for it until
    /// something writes one.
    /// Omit the resource, name, or type on a terminal and this asks for
    /// every value it wasn't given. Under `--json`, or when stdin isn't a
    /// terminal, a missing one is an error instead.
    Create {
        /// Resource id or name; omit it to be prompted
        resource: Option<String>,

        /// Name: a letter or underscore, then letters, digits, or underscores
        ///
        /// Cannot be one of the row's own columns (`id`, `created_at`,
        /// `updated_at`, `deleted_at`, `data`) — such a field is stored but
        /// never read back. Omit it to be prompted.
        name: Option<String>,

        /// Field type, e.g. string, number, boolean, datetime, timestamp,
        /// json, uuid, text, enum, relation
        ///
        /// Omit it to pick from a list.
        #[arg(long)]
        r#type: Option<String>,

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

        /// Human-readable label shown in place of the field name
        #[arg(long)]
        display_name: Option<String>,

        /// Optional human description
        #[arg(long)]
        description: Option<String>,

        /// MIME type hint for the field's value
        #[arg(long)]
        content_type: Option<String>,

        /// Default value, as a JSON scalar, array, or object
        #[arg(long, value_parser = crate::flags::json_value)]
        default_value: Option<Value>,

        /// Allowed values for an `enum` field; repeat or separate with commas
        #[arg(long, value_delimiter = ',')]
        enum_values: Vec<String>,

        /// Validation rules, as a JSON array
        #[arg(long, value_parser = crate::flags::json_array)]
        validations: Option<Value>,

        /// Generation rule for a computed field, as a JSON object
        #[arg(long, value_parser = crate::flags::json_value)]
        generated_from: Option<Value>,

        /// Relation config for a `relation` field, as a JSON object
        #[arg(long, value_parser = crate::flags::json_value)]
        relations: Option<Value>,
    },

    /// Update a field
    ///
    /// The field's name can't be changed here — there is no `--name` flag —
    /// so the physical index this may reconcile keeps a stable name across
    /// the update.
    Update {
        /// Resource id or name
        resource: String,

        /// Field id or name
        field: String,

        /// Field type, e.g. string, number, boolean, datetime, timestamp,
        /// json, uuid, text, enum, relation
        #[arg(long)]
        r#type: Option<String>,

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

        /// Set the human-readable label shown in place of the field name
        #[arg(long, conflicts_with = "clear_display_name")]
        display_name: Option<String>,

        /// Clear the display name back to none
        #[arg(long)]
        clear_display_name: bool,

        /// Set the human description
        #[arg(long, conflicts_with = "clear_description")]
        description: Option<String>,

        /// Clear the description back to none
        #[arg(long)]
        clear_description: bool,

        /// Set the MIME type hint for the field's value
        #[arg(long, conflicts_with = "clear_content_type")]
        content_type: Option<String>,

        /// Clear the content type back to none
        #[arg(long)]
        clear_content_type: bool,

        /// Set the default value, as a JSON scalar, array, or object
        #[arg(long, value_parser = crate::flags::json_value)]
        default_value: Option<Value>,

        /// Set the allowed values for an `enum` field; repeat or separate
        /// with commas
        #[arg(long, value_delimiter = ',')]
        enum_values: Vec<String>,

        /// Set the validation rules, as a JSON array
        #[arg(long, value_parser = crate::flags::json_array)]
        validations: Option<Value>,

        /// Set the generation rule for a computed field, as a JSON object
        #[arg(long, value_parser = crate::flags::json_value, conflicts_with = "clear_generated_from")]
        generated_from: Option<Value>,

        /// Clear the generation rule back to none
        #[arg(long)]
        clear_generated_from: bool,

        /// Set the relation config for a `relation` field, as a JSON object
        #[arg(long, value_parser = crate::flags::json_value, conflicts_with = "clear_relations")]
        relations: Option<Value>,

        /// Clear the relation config back to none
        #[arg(long)]
        clear_relations: bool,
    },

    /// Delete a field
    ///
    /// Refused without --yes. Existing rows keep the key in their `data`
    /// column either way; nothing in this codebase strips it. --purge also
    /// drops the field's physical data index, if it had one.
    Delete {
        /// Resource id or name
        resource: String,

        /// Field id or name
        field: String,

        /// Confirm the deletion without prompting
        #[arg(long)]
        yes: bool,

        /// Also drop the physical data index, if this field had one
        #[arg(long)]
        purge: bool,
    },
}

impl FieldsArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        // Checked before any DB work, mirroring `resources/mod.rs`'s `--yes`
        // guard: never prompts, so this is safe for scripts and agents.
        if let FieldsCommand::Delete { yes, .. } = &self.command
            && !*yes
        {
            return Err(crate::CliError::new(
                crate::Code::ArgsConfirmationRequired,
                "`fields delete` permanently removes the field's metadata",
            )
            .with_step("Re-run with `--yes` to confirm."));
        }

        // Also checked before any DB work: a usage error shouldn't have to wait
        // on a database connection. Only reachable when nothing can be asked —
        // under `--json`, or off a terminal.
        if !interactive::available(ctx.json)
            && let Some(arg) = self.command.missing_arg()
        {
            return Err(interactive::missing(arg, ctx.json));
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
            let registry = registry::Fields::new(Arc::clone(&db));
            // `db::Resources` has `find()`, which accepts a UUID or a name
            // and also returns a resource's fields; `registry::Fields`
            // doesn't expose either.
            let finder = db::Resources::new(db);

            match &self.command {
                FieldsCommand::List { resource } => {
                    handle_list(&registry, &finder, ctx.json, resource.as_deref()).await
                }

                FieldsCommand::View { resource, field } => {
                    handle_view(&finder, ctx.json, resource, field).await
                }

                FieldsCommand::Create {
                    resource,
                    name,
                    r#type,
                    required,
                    optional,
                    sortable,
                    not_sortable,
                    searchable,
                    not_searchable,
                    unique,
                    not_unique,
                    display_name,
                    description,
                    content_type,
                    default_value,
                    enum_values,
                    validations,
                    generated_from,
                    relations,
                } => {
                    let given = Partial {
                        resource: resource.clone(),
                        name: name.clone(),
                        field_type: r#type.clone(),
                        required: optional_bool(*required, *optional),
                        sortable: optional_bool(*sortable, *not_sortable),
                        searchable: optional_bool(*searchable, *not_searchable),
                        unique: optional_bool(*unique, *not_unique),
                        enum_values: (!enum_values.is_empty()).then(|| enum_values.clone()),
                    };
                    let answers =
                        resolve_answers(given, &finder, ctx.json, relations.is_some()).await?;

                    // Resolved first so `resource_id` is real and a bad
                    // resource fails with a clear message, not a raw FK
                    // violation from the insert.
                    let resource_row = require_resource(&finder, &answers.resource).await?;
                    let input = types::CreateFieldInput {
                        resource_id: resource_row.id,
                        name: answers.name,
                        field_type: answers.field_type,
                        required: answers.required,
                        sortable: answers.sortable,
                        searchable: answers.searchable,
                        unique: answers.unique,
                        display_name: display_name.clone(),
                        description: description.clone(),
                        content_type: content_type.clone(),
                        default_value: default_value.clone(),
                        enum_values: answers.enum_values,
                        validations: array_items(validations.as_ref()),
                        generated_from: generated_from.clone(),
                        relations: relations.clone(),
                    };
                    handle_create(&registry, &manager, ctx.json, resource_row, input).await
                }

                FieldsCommand::Update {
                    resource,
                    field,
                    r#type,
                    required,
                    optional,
                    sortable,
                    not_sortable,
                    searchable,
                    not_searchable,
                    unique,
                    not_unique,
                    display_name,
                    clear_display_name,
                    description,
                    clear_description,
                    content_type,
                    clear_content_type,
                    default_value,
                    enum_values,
                    validations,
                    generated_from,
                    clear_generated_from,
                    relations,
                    clear_relations,
                } => {
                    // Resolved here rather than inside `handle_update`, to
                    // keep that function's argument count under clippy's
                    // limit.
                    let (resource_row, target) = require_field(&finder, resource, field).await?;
                    let input = types::UpdateFieldInput {
                        field_type: r#type.clone(),
                        required: optional_bool(*required, *optional),
                        sortable: optional_bool(*sortable, *not_sortable),
                        searchable: optional_bool(*searchable, *not_searchable),
                        unique: optional_bool(*unique, *not_unique),
                        display_name: patch_string(display_name.clone(), *clear_display_name),
                        description: patch_string(description.clone(), *clear_description),
                        content_type: patch_string(content_type.clone(), *clear_content_type),
                        default_value: default_value.clone(),
                        enum_values: (!enum_values.is_empty()).then(|| enum_values.clone()),
                        validations: array_items(validations.as_ref()),
                        generated_from: patch_value(generated_from.clone(), *clear_generated_from),
                        relations: patch_value(relations.clone(), *clear_relations),
                    };
                    handle_update(&registry, &manager, ctx.json, resource_row, target, input).await
                }

                FieldsCommand::Delete {
                    resource,
                    field,
                    purge,
                    ..
                } => {
                    let (resource_row, target) = require_field(&finder, resource, field).await?;
                    handle_delete(&registry, &manager, ctx.json, resource_row, target, *purge).await
                }
            }
        })
    }
}

impl FieldsCommand {
    /// The first `create` argument that wasn't given, for the pre-flight guard.
    fn missing_arg(&self) -> Option<&'static str> {
        let Self::Create {
            resource,
            name,
            r#type,
            ..
        } = self
        else {
            return None;
        };
        Partial {
            resource: resource.clone(),
            name: name.clone(),
            field_type: r#type.clone(),
            ..Partial::default()
        }
        .complete()
        .err()
        .map(|given| given.missing_arg())
    }
}

/// The `fields create` values the wizard can supply, as parsed. Whatever is
/// still `None` is what gets asked about.
#[derive(Debug, Default)]
struct Partial {
    resource: Option<String>,
    name: Option<String>,
    field_type: Option<String>,
    required: Option<bool>,
    sortable: Option<bool>,
    searchable: Option<bool>,
    unique: Option<bool>,
    enum_values: Option<Vec<String>>,
}

/// Every value `handle_create` needs, however it was obtained.
#[derive(Debug, PartialEq, Eq)]
struct Answers {
    resource: String,
    name: String,
    field_type: String,
    required: Option<bool>,
    sortable: Option<bool>,
    searchable: Option<bool>,
    unique: Option<bool>,
    enum_values: Option<Vec<String>>,
}

impl Partial {
    /// `Ok` when the command line named a resource, a name and a type, so
    /// nothing needs asking; `Err(self)` hands the partial back to prompt on.
    fn complete(self) -> Result<Answers, Self> {
        let (Some(resource), Some(name), Some(field_type)) = (
            self.resource.as_deref(),
            self.name.as_deref(),
            self.field_type.as_deref(),
        ) else {
            return Err(self);
        };
        Ok(Answers {
            resource: resource.to_owned(),
            name: name.to_owned(),
            field_type: field_type.to_owned(),
            required: self.required,
            sortable: self.sortable,
            searchable: self.searchable,
            unique: self.unique,
            enum_values: self.enum_values,
        })
    }

    /// The first absent required argument, named the way its help text does.
    const fn missing_arg(&self) -> &'static str {
        if self.resource.is_none() {
            "RESOURCE"
        } else if self.name.is_none() {
            "NAME"
        } else {
            "--type"
        }
    }

    /// Ask for everything the command line didn't supply.
    ///
    /// `choices` are the existing resource names, offered as a list; an empty
    /// slice falls back to typing one, so a registry with no resources yet
    /// still gives a usable error rather than an empty menu.
    fn prompt(
        self,
        choices: &[String],
        relations_given: bool,
        menus: interactive::Menus,
        reader: &mut dyn BufRead,
        writer: &mut dyn Write,
    ) -> crate::Result<Answers> {
        let resource = match self.resource {
            Some(given) => given,
            None if choices.is_empty() => {
                interactive::ask(interactive::identifier("Resource"), reader, writer)?
            }
            None => interactive::select(
                Select::new("Resource", choices.to_vec()).default(0),
                menus,
                reader,
                writer,
            )?,
        };

        let name = match self.name {
            Some(given) => given,
            None => interactive::ask(interactive::field_name("Field name"), reader, writer)?,
        };

        let field_type = match self.field_type {
            Some(given) => given,
            None => interactive::select(
                Select::new("Field type", types::FieldType::ALL.iter().copied()).default(0),
                menus,
                reader,
                writer,
            )?
            .to_owned(),
        };

        // The registry rejects a `relation` field without a `relations`
        // object, and that object is JSON — more than a line prompt can ask
        // for. Say so now rather than after every remaining question.
        if field_type == "relation" && !relations_given {
            return Err(crate::CliError::new(
                crate::Code::ArgsMissingRequired,
                "a `relation` field needs `--relations`, a JSON object with `resource`, `field` \
                 and `type`",
            )
            .with_step(
                "Re-run with it, e.g. --relations \
                 '{\"resource\":\"authors\",\"field\":\"id\",\"type\":\"many_to_one\"}'",
            ));
        }

        let enum_values = match self.enum_values {
            Some(given) => Some(given),
            None if field_type == "enum" => Some(prompt_enum_values(reader, writer)?),
            None => None,
        };

        let required = ask_shape(self.required, "Reject writes that omit it?", reader, writer)?;
        let sortable = ask_shape(self.sortable, "Sortable?", reader, writer)?;
        let searchable = ask_shape(self.searchable, "Usable in text search?", reader, writer)?;
        let unique = ask_shape(self.unique, "Enforce distinct values?", reader, writer)?;

        Ok(Answers {
            resource,
            name,
            field_type,
            required,
            sortable,
            searchable,
            unique,
            enum_values,
        })
    }
}

/// The `create` values, taken from the command line or asked for.
async fn resolve_answers(
    given: Partial,
    finder: &db::Resources,
    json: bool,
    relations_given: bool,
) -> crate::Result<Answers> {
    match given.complete() {
        Ok(answers) => Ok(answers),
        Err(given) if interactive::available(json) => {
            let choices = resource_names(finder).await?;
            let (mut reader, mut writer) = interactive::streams();
            given.prompt(
                &choices,
                relations_given,
                interactive::Menus::detect(),
                &mut reader,
                &mut writer,
            )
        }
        Err(given) => Err(interactive::missing(given.missing_arg(), json)),
    }
}

/// A shape flag: already given means already answered, so don't ask again.
fn ask_shape(
    given: Option<bool>,
    question: &str,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<Option<bool>> {
    given.map_or_else(
        || interactive::confirm(Confirm::new(question).default(false), reader, writer).map(Some),
        |given| Ok(Some(given)),
    )
}

/// An `enum` field with no values is rejected by the registry, so keep asking
/// until there is at least one.
fn prompt_enum_values(
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<Vec<String>> {
    let answer = interactive::ask(
        prompt::Ask::text("Allowed values, comma-separated").validate(|value: &String| {
            if interactive::split_list(value).is_empty() {
                Err("an enum field needs at least one value".to_owned())
            } else {
                Ok(())
            }
        }),
        reader,
        writer,
    )?;
    Ok(interactive::split_list(&answer))
}

/// Existing resource names, for the wizard's resource menu. A lookup failure
/// is not fatal: fall back to typing a name and let `require_resource` report
/// the real problem.
async fn resource_names(finder: &db::Resources) -> crate::Result<Vec<String>> {
    Ok(finder
        .list()
        .await
        .map(|rows| rows.into_iter().map(|row| row.name).collect())
        .unwrap_or_default())
}

async fn handle_list(
    registry: &registry::Fields,
    finder: &db::Resources,
    json: bool,
    resource: Option<&str>,
) -> crate::Result<()> {
    let resource_id = match resource {
        Some(name) => Some(require_resource(finder, name).await?.id),
        None => None,
    };

    let rows = registry
        .list(db::FieldsFilter { resource_id })
        .await
        .map_err(|e| errors::render_registry_error(e, resource))?;

    if json {
        return crate::json::print(&rows);
    }
    if rows.is_empty() {
        output::status(format_args!("No fields."))?;
        return Ok(());
    }

    if resource_id.is_some() {
        let table_rows: Vec<Vec<String>> = rows.iter().map(field_row_cells).collect();
        return crate::table::render(
            &[
                "NAME",
                "TYPE",
                "REQUIRED",
                "SORTABLE",
                "SEARCHABLE",
                "UNIQUE",
            ],
            &table_rows,
        );
    }

    // Unscoped: one extra lookup to label each row with its resource name
    // rather than a raw `resource_id` uuid.
    let resources = finder.list().await.map_err(crate::CliError::from)?;
    let name_by_id: HashMap<Uuid, String> = resources.into_iter().map(|r| (r.id, r.name)).collect();
    let table_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            let mut cells = field_row_cells(row);
            cells.insert(
                0,
                name_by_id
                    .get(&row.resource_id)
                    .cloned()
                    .unwrap_or_default(),
            );
            cells
        })
        .collect();
    crate::table::render(
        &[
            "RESOURCE",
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

/// `list`'s row cells common to both the scoped and unscoped table; the
/// unscoped caller prepends a `RESOURCE` cell.
///
/// No id column: a 36-character uuid forces every row to wrap on an
/// 80-column terminal, and every subcommand addresses a field as
/// `RESOURCE FIELD` by name anyway. `fields view` and `--json` still carry
/// the id.
fn field_row_cells(row: &db::FieldRow) -> Vec<String> {
    vec![
        row.name.clone(),
        row.field_type.clone(),
        flag_label(row.required).to_owned(),
        flag_label(row.sortable).to_owned(),
        flag_label(row.searchable).to_owned(),
        flag_label(row.is_unique).to_owned(),
    ]
}

async fn handle_view(
    finder: &db::Resources,
    json: bool,
    resource: &str,
    field: &str,
) -> crate::Result<()> {
    let (resource_row, target) = require_field(finder, resource, field).await?;

    if json {
        return crate::json::print(&target);
    }
    crate::table::key_values(&identity(&target, &resource_row.name))
}

async fn handle_create(
    registry: &registry::Fields,
    manager: &db::Manager,
    json: bool,
    resource: db::ResourceRow,
    input: types::CreateFieldInput,
) -> crate::Result<()> {
    let row = registry
        .create(input)
        .await
        .map_err(|e| errors::render_registry_error(e, Some(&resource.name)))?;

    // Both sanitize internally, so they take the *resource* name.
    let index = if needs_index(row.sortable, row.is_unique, &row.field_type) {
        Some(
            manager
                .ensure_data_key_index(&resource.name, &row.name, row.is_unique)
                .await
                .map_err(|e| create_provisioning_error(&resource.name, &row.name, &e))?,
        )
    } else {
        None
    };

    note(
        json,
        format_args!(
            "Created field `{}` on resource `{}`{}. {CACHE_NOTE}",
            row.name,
            resource.name,
            index_note(index.as_deref()),
        ),
    )?;
    if json {
        crate::json::print(&json::FieldCreated {
            field: &row,
            index: index.as_deref(),
        })
    } else {
        crate::table::record_or_id(&identity(&row, &resource.name), &row.id.to_string())
    }
}

async fn handle_update(
    registry: &registry::Fields,
    manager: &db::Manager,
    json: bool,
    resource_row: db::ResourceRow,
    target: db::FieldRow,
    input: types::UpdateFieldInput,
) -> crate::Result<()> {
    let updated = registry
        .update(target.id, input)
        .await
        .map_err(|e| errors::render_registry_error(e, Some(&resource_row.name)))?
        .ok_or_else(|| {
            crate::CliError::new(
                crate::Code::RegistryConcurrentModification,
                format!(
                    "field `{}` on resource `{}` was deleted by something else while this \
                     command ran",
                    target.name, resource_row.name
                ),
            )
            .with_step("Re-run the command to see the current state.")
        })?;

    let before = (
        needs_index(target.sortable, target.is_unique, &target.field_type),
        target.is_unique,
    );
    let after = (
        needs_index(updated.sortable, updated.is_unique, &updated.field_type),
        updated.is_unique,
    );

    let change = if before == after {
        IndexChange::Unchanged(
            after
                .0
                .then(|| db::Manager::data_key_index_name(&resource_row.name, &target.name)),
        )
    } else if !after.0 {
        manager
            .drop_data_key_index(&resource_row.name, &target.name)
            .await
            .map_err(|e| update_provisioning_error(&resource_row.name, &target.name, &e))?;
        IndexChange::Dropped
    } else {
        // The index name doesn't encode uniqueness, so `CREATE UNIQUE INDEX
        // IF NOT EXISTS` would silently no-op against an existing non-unique
        // index of the same name instead of upgrading it — flipping
        // `--unique` on would appear to succeed while enforcing nothing.
        // Dropping first forces the recreate to pick up the new uniqueness.
        manager
            .drop_data_key_index(&resource_row.name, &target.name)
            .await
            .map_err(|e| update_provisioning_error(&resource_row.name, &target.name, &e))?;
        IndexChange::Provisioned(
            manager
                .ensure_data_key_index(&resource_row.name, &target.name, after.1)
                .await
                .map_err(|e| update_provisioning_error(&resource_row.name, &target.name, &e))?,
        )
    };

    note(
        json,
        format_args!(
            "Updated field `{}` on resource `{}`{}. {CACHE_NOTE}",
            target.name,
            resource_row.name,
            change.note(),
        ),
    )?;
    if json {
        crate::json::print(&json::FieldUpdated {
            field: &updated,
            index: change.name(),
        })?;
    } else {
        crate::table::record_if_tty(&identity(&updated, &resource_row.name))?;
    }
    Ok(())
}

async fn handle_delete(
    registry: &registry::Fields,
    manager: &db::Manager,
    json: bool,
    resource_row: db::ResourceRow,
    target: db::FieldRow,
    purge: bool,
) -> crate::Result<()> {
    let deleted = registry
        .delete(target.id)
        .await
        .map_err(|e| errors::render_registry_error(e, Some(&resource_row.name)))?;
    if !deleted {
        return Err(crate::CliError::new(
            crate::Code::RegistryConcurrentModification,
            format!(
                "field `{}` on resource `{}` was deleted by something else while this command ran",
                target.name, resource_row.name
            ),
        )
        .with_step("Re-run the command to see the current state."));
    }

    if purge {
        manager
            .drop_data_key_index(&resource_row.name, &target.name)
            .await
            .map_err(|e| {
                crate::CliError::new(
                    crate::Code::RegistryProvisioningIncomplete,
                    format!(
                        "deleted field `{}` on resource `{}` but failed to drop its data index",
                        target.name, resource_row.name
                    ),
                )
                .with_detail(format!(
                    "{e}\nIts metadata is gone but the index may still exist."
                ))
                .with_step("Drop the leftover index by hand.")
            })?;
    }

    note(
        json,
        format_args!(
            "Deleted field `{}` from resource `{}`{}. Existing rows keep the key in their \
             `data` column; nothing strips it automatically. {CACHE_NOTE}",
            target.name,
            resource_row.name,
            if purge {
                " and purged its data index"
            } else {
                ""
            }
        ),
    )?;
    if json {
        crate::json::print(&json::FieldDeleted {
            id: target.id,
            name: &target.name,
            resource: &resource_row.name,
            purged: purge,
        })?;
    }
    Ok(())
}

/// Resolve `name` (a UUID or a resource name) to its row, turning "no match"
/// into a clear CLI error rather than a silent no-op. Mirrors
/// `resources/mod.rs`'s `require_resource`.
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

/// Resolve `resource` and then `field` (a UUID or a field name) within it, in
/// one `finder.find` call — it already returns the resource's fields
/// alongside it, so no second query is needed to match `field`.
async fn require_field(
    finder: &db::Resources,
    resource: &str,
    field: &str,
) -> crate::Result<(db::ResourceRow, db::FieldRow)> {
    let found = finder
        .find(resource)
        .await
        .map_err(crate::CliError::from)?
        .ok_or_else(|| {
            crate::CliError::not_found(
                format!("no resource named `{resource}`"),
                "charter resources ls",
            )
        })?;

    let matched = if let Ok(id) = Uuid::parse_str(field) {
        found.fields.into_iter().find(|f| f.id == id)
    } else {
        found.fields.into_iter().find(|f| f.name == field)
    }
    .ok_or_else(|| {
        crate::CliError::not_found(
            format!("resource `{resource}` has no field named `{field}`"),
            &format!("charter fields ls {resource}"),
        )
    })?;

    Ok((found.resource, matched))
}

/// Build the "created but not provisioned" error for a `create` step
/// (`ensure_data_key_index`) that fails after the metadata row already
/// committed. Not transactional, on purpose, mirroring `config::sync`: the
/// field is registered but its unique/sortable/relation constraint isn't
/// enforced at the database level yet.
fn create_provisioning_error(resource: &str, field: &str, err: &db::Error) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RegistryProvisioningIncomplete,
        format!("created field `{field}` on resource `{resource}` but failed to provision its data index"),
    )
    .with_detail(format!(
        "{err}\nThe field is registered but its unique/sortable/relation constraint isn't \
         enforced at the database level yet."
    ))
    .with_step(format!(
        "Re-run the same `charter fields update {resource} {field}` — it is idempotent."
    ))
    .with_step(format!(
        "Or run `charter fields delete {resource} {field} --yes` and try again."
    ))
}

/// Same shape as [`create_provisioning_error`] for the index-reconciliation
/// step of `update`: the metadata patch already committed by the time this
/// can fail.
fn update_provisioning_error(resource: &str, field: &str, err: &db::Error) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RegistryProvisioningIncomplete,
        format!("updated field `{field}` on resource `{resource}` but failed to reconcile its data index"),
    )
    .with_detail(format!(
        "{err}\nThe field's metadata reflects the update but its physical index may not."
    ))
    .with_step(format!(
        "Re-run the same `charter fields update {resource} {field}` — it is idempotent."
    ))
    .with_step(format!(
        "Or run `charter fields delete {resource} {field} --yes` and try again."
    ))
}

/// What `update` did to the field's physical index. Dropping one is a DDL
/// change the operator should hear about, so the three outcomes stay
/// distinguishable in the prose.
enum IndexChange {
    /// No DDL ran. Carries the index the field already had, if any, so
    /// `--json` keeps reporting what actually exists rather than `null`.
    Unchanged(Option<String>),
    Dropped,
    Provisioned(String),
}

impl IndexChange {
    /// The index this field has now, which is `None` after a drop.
    fn name(&self) -> Option<&str> {
        match self {
            Self::Unchanged(existing) => existing.as_deref(),
            Self::Provisioned(name) => Some(name),
            Self::Dropped => None,
        }
    }

    fn note(&self) -> String {
        match self {
            Self::Unchanged(_) => String::new(),
            Self::Dropped => " and dropped its data index".to_owned(),
            Self::Provisioned(name) => format!(" and provisioned data index `{name}`"),
        }
    }
}

/// Prose fragment naming the index `create` provisioned, or nothing when the
/// field didn't need one.
fn index_note(index: Option<&str>) -> String {
    index.map_or_else(String::new, |name| {
        format!(" and provisioned data index `{name}`")
    })
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}

/// Collapse a `--x`/`--not-x` (or `--x`/`--optional`) flag pair: `no` wins if
/// both are somehow true, `yes` if only it's set, `None` if neither is.
const fn optional_bool(yes: bool, no: bool) -> Option<bool> {
    if no {
        Some(false)
    } else if yes {
        Some(true)
    } else {
        None
    }
}

/// Collapse a `--x`/`--clear-x` string flag pair into a [`Patch`].
fn patch_string(value: Option<String>, clear: bool) -> Patch<String> {
    if clear {
        Patch::Clear
    } else if let Some(v) = value {
        Patch::Set(v)
    } else {
        Patch::Unchanged
    }
}

/// Unwrap a `--validations` value into the element list the input type wants.
/// `crate::flags::json_array` already rejected anything that isn't an array,
/// so a non-array here can only mean the flag was absent.
fn array_items(value: Option<&Value>) -> Option<Vec<Value>> {
    value.and_then(Value::as_array).cloned()
}

/// Collapse a `--x`/`--clear-x` JSON flag pair into a [`Patch`].
fn patch_value(value: Option<Value>, clear: bool) -> Patch<Value> {
    if clear {
        Patch::Clear
    } else if let Some(v) = value {
        Patch::Set(v)
    } else {
        Patch::Unchanged
    }
}

/// Whether a field needs a physical per-field jsonb index. Mirrors
/// `config::sync::needs_jsonb_key_index`'s rule, which provisions the same
/// index during `charter import config`.
const fn needs_index(sortable: bool, unique: bool, field_type: &str) -> bool {
    db::needs_data_key_index(sortable, unique, field_type)
}

/// The label/value pairs describing a field, shared by every subcommand that
/// renders one. `resource_name` is the caller's already-resolved resource
/// name, shown in place of the row's raw `resource_id` uuid.
fn identity(row: &db::FieldRow, resource_name: &str) -> Vec<(&'static str, String)> {
    let mut pairs = vec![
        ("id", row.id.to_string()),
        ("resource", resource_name.to_owned()),
        ("name", row.name.clone()),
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
        pairs.push(("enum_values", render_enum_values(v)));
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

/// Render `enum_values` the way it was typed in — comma-joined — when it's a
/// JSON array of plain strings, which is the only shape `--enum-values` ever
/// produces. Anything else (hand-edited via the HTTP API, say) falls back to
/// compact JSON rather than losing information.
fn render_enum_values(value: &Value) -> String {
    value.as_array().map_or_else(
        || value.to_string(),
        |items| {
            items
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .map_or_else(|| value.to_string(), |strings| strings.join(","))
        },
    )
}

/// `resources` labels its flags with a category and a value (`state:
/// enabled`), but every flag here is already a predicate, so repeating it
/// would read `required: required` / `required: optional`. A plain yes/no
/// also keeps the eight-column `list` table narrow.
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

    fn only(resource: &str) -> Vec<String> {
        vec![resource.to_owned()]
    }

    /// Tests drive a `Cursor`, so menus must stay numbered: `cargo test`
    /// inherits the terminal's stdin, and the key picker would block on it.
    const NUMBERED: interactive::Menus = interactive::Menus::Numbered;

    /// Standalone parser to exercise flag defaults without the whole
    /// `charter` command tree in the way.
    #[derive(clap::Parser, Debug)]
    struct OnlyFields {
        #[command(flatten)]
        args: FieldsArgs,
    }

    fn parse(argv: &[&str]) -> FieldsArgs {
        OnlyFields::try_parse_from(argv).expect("parse").args
    }

    #[test]
    fn the_derive_is_well_formed() {
        <FieldsArgs as clap::Args>::augment_args(clap::Command::new("fields")).debug_assert();
    }

    #[test]
    fn required_and_optional_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "create",
            "posts",
            "slug",
            "--type",
            "string",
            "--required",
            "--optional",
        ])
        .expect_err("--required and --optional conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn sortable_and_not_sortable_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "create",
            "posts",
            "slug",
            "--type",
            "string",
            "--sortable",
            "--not-sortable",
        ])
        .expect_err("--sortable and --not-sortable conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn searchable_and_not_searchable_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "create",
            "posts",
            "slug",
            "--type",
            "string",
            "--searchable",
            "--not-searchable",
        ])
        .expect_err("--searchable and --not-searchable conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn unique_and_not_unique_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "create",
            "posts",
            "slug",
            "--type",
            "string",
            "--unique",
            "--not-unique",
        ])
        .expect_err("--unique and --not-unique conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn display_name_and_clear_display_name_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "update",
            "posts",
            "slug",
            "--display-name",
            "Slug",
            "--clear-display-name",
        ])
        .expect_err("--display-name and --clear-display-name conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn description_and_clear_description_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "update",
            "posts",
            "slug",
            "--description",
            "x",
            "--clear-description",
        ])
        .expect_err("--description and --clear-description conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn content_type_and_clear_content_type_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "update",
            "posts",
            "slug",
            "--content-type",
            "text/plain",
            "--clear-content-type",
        ])
        .expect_err("--content-type and --clear-content-type conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn generated_from_and_clear_generated_from_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "update",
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
    fn relations_and_clear_relations_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "update",
            "posts",
            "slug",
            "--relations",
            "{}",
            "--clear-relations",
        ])
        .expect_err("--relations and --clear-relations conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn show_alias_resolves_to_view() {
        let args = parse(&["fields", "show", "posts", "slug"]);
        assert!(matches!(
            args.command,
            FieldsCommand::View { resource, field }
                if resource == "posts" && field == "slug"
        ));
    }

    #[test]
    fn create_parses_bare_so_every_value_can_be_prompted_for() {
        let args = parse(&["fields", "create"]);

        assert!(matches!(
            args.command,
            FieldsCommand::Create {
                resource: None,
                name: None,
                r#type: None,
                ..
            }
        ));
    }

    #[test]
    fn create_parses_with_positionals_but_no_type() {
        let args = parse(&["fields", "create", "posts", "slug"]);

        assert!(matches!(
            args.command,
            FieldsCommand::Create { r#type: None, .. }
        ));
    }

    #[test]
    fn the_preflight_guard_names_the_first_missing_create_arg() {
        let args = parse(&["fields", "create", "posts", "slug"]);

        assert_eq!(args.command.missing_arg(), Some("--type"));
    }

    #[test]
    fn the_preflight_guard_passes_a_complete_create() {
        let args = parse(&["fields", "create", "posts", "slug", "--type", "string"]);

        assert_eq!(args.command.missing_arg(), None);
    }

    #[test]
    fn the_preflight_guard_ignores_other_subcommands() {
        assert_eq!(parse(&["fields", "list"]).command.missing_arg(), None);
    }

    #[test]
    fn a_complete_command_line_needs_no_prompting() {
        let given = Partial {
            resource: Some("posts".to_owned()),
            name: Some("slug".to_owned()),
            field_type: Some("string".to_owned()),
            required: Some(true),
            ..Partial::default()
        };

        let answers = given.complete().expect("nothing left to ask");

        assert_eq!(answers.name, "slug");
        assert_eq!(answers.required, Some(true));
    }

    #[test]
    fn missing_arg_names_the_first_absent_one() {
        assert_eq!(Partial::default().missing_arg(), "RESOURCE");
        assert_eq!(
            Partial {
                resource: Some("posts".to_owned()),
                ..Partial::default()
            }
            .missing_arg(),
            "NAME"
        );
        assert_eq!(
            Partial {
                resource: Some("posts".to_owned()),
                name: Some("slug".to_owned()),
                ..Partial::default()
            }
            .missing_arg(),
            "--type"
        );
    }

    #[test]
    fn the_wizard_picks_the_resource_and_type_from_their_lists() {
        let mut out = Vec::new();

        // resource 1, name, type 1 (string), then four shape defaults.
        let answers = Partial::default()
            .prompt(
                &only("posts"),
                false,
                NUMBERED,
                &mut input("1\nslug\n1\n\n\n\n\n"),
                &mut out,
            )
            .unwrap();

        assert_eq!(answers.resource, "posts");
        assert_eq!(answers.name, "slug");
        assert_eq!(answers.field_type, "string");
        assert_eq!(answers.required, Some(false));
        assert_eq!(answers.enum_values, None);
        let printed = String::from_utf8(out).unwrap();
        assert!(printed.contains("1 - posts"), "{printed}");
        assert!(printed.contains("1 - string"), "{printed}");
    }

    #[test]
    fn the_wizard_types_the_resource_when_there_are_none_to_pick_from() {
        let mut out = Vec::new();

        let answers = Partial::default()
            .prompt(
                &[],
                false,
                NUMBERED,
                &mut input("posts\nslug\n1\n\n\n\n\n"),
                &mut out,
            )
            .unwrap();

        assert_eq!(answers.resource, "posts");
        assert!(String::from_utf8(out).unwrap().starts_with("Resource: "));
    }

    #[test]
    fn the_wizard_asks_an_enum_field_for_its_values() {
        let mut out = Vec::new();

        // Type 9 is `enum`.
        let answers = Partial::default()
            .prompt(
                &only("posts"),
                false,
                NUMBERED,
                &mut input("1\nstatus\n9\ndraft, live\n\n\n\n\n"),
                &mut out,
            )
            .unwrap();

        assert_eq!(answers.field_type, "enum");
        assert_eq!(
            answers.enum_values,
            Some(vec!["draft".to_owned(), "live".to_owned()])
        );
    }

    #[test]
    fn the_wizard_keeps_asking_an_enum_field_until_it_has_a_value() {
        let mut out = Vec::new();

        let answers = Partial::default()
            .prompt(
                &only("posts"),
                false,
                NUMBERED,
                &mut input("1\nstatus\n9\n,\ndraft\n\n\n\n\n"),
                &mut out,
            )
            .unwrap();

        assert_eq!(answers.enum_values, Some(vec!["draft".to_owned()]));
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("needs at least one value")
        );
    }

    #[test]
    fn the_wizard_refuses_a_relation_field_without_the_relations_flag() {
        let mut out = Vec::new();

        // Type 10 is `relation`.
        let err = Partial::default()
            .prompt(
                &only("posts"),
                false,
                NUMBERED,
                &mut input("1\nauthor\n10\n"),
                &mut out,
            )
            .expect_err("relations is JSON, not a line prompt");

        assert!(err.to_string().contains("--relations"), "{err}");
    }

    #[test]
    fn the_wizard_skips_a_relation_check_when_relations_was_given() {
        let mut out = Vec::new();

        let answers = Partial::default()
            .prompt(
                &only("posts"),
                true,
                NUMBERED,
                &mut input("1\nauthor\n10\n\n\n\n\n"),
                &mut out,
            )
            .unwrap();

        assert_eq!(answers.field_type, "relation");
    }

    #[test]
    fn the_wizard_does_not_reask_a_shape_flag_that_was_given() {
        let mut out = Vec::new();

        let answers = Partial {
            resource: Some("posts".to_owned()),
            name: Some("slug".to_owned()),
            field_type: Some("string".to_owned()),
            required: Some(true),
            unique: Some(true),
            ..Partial::default()
        }
        .prompt(
            &only("posts"),
            false,
            NUMBERED,
            &mut input("\n\n"),
            &mut out,
        )
        .unwrap();

        assert_eq!(answers.required, Some(true));
        assert_eq!(answers.unique, Some(true));
        let printed = String::from_utf8(out).unwrap();
        assert!(!printed.contains("Reject writes"), "{printed}");
        assert!(printed.contains("Sortable?"), "{printed}");
    }

    #[test]
    fn ls_is_the_canonical_name_for_list() {
        assert!(matches!(
            parse(&["fields", "ls", "posts"]).command,
            FieldsCommand::List { resource } if resource.as_deref() == Some("posts")
        ));
    }

    #[test]
    fn list_still_works_as_an_alias_for_ls() {
        assert!(matches!(
            parse(&["fields", "list"]).command,
            FieldsCommand::List { resource: None }
        ));
    }

    #[test]
    fn list_parses_with_the_optional_resource_positional() {
        let args = parse(&["fields", "list", "posts"]);
        assert!(matches!(
            args.command,
            FieldsCommand::List { resource: Some(r) } if r == "posts"
        ));
    }

    #[test]
    fn list_parses_without_the_optional_resource_positional() {
        let args = parse(&["fields", "list"]);
        assert!(matches!(
            args.command,
            FieldsCommand::List { resource: None }
        ));
    }

    #[test]
    fn enum_values_accepts_comma_separated_and_repeated_forms_together() {
        let args = parse(&[
            "fields",
            "create",
            "posts",
            "status",
            "--type",
            "enum",
            "--enum-values",
            "a,b",
            "--enum-values",
            "c",
        ]);
        let FieldsCommand::Create { enum_values, .. } = args.command else {
            panic!("expected Create");
        };
        assert_eq!(
            enum_values,
            vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
        );
    }

    #[test]
    fn validations_rejects_malformed_json() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "create",
            "posts",
            "slug",
            "--type",
            "string",
            "--validations",
            "{not json}",
        ])
        .expect_err("malformed JSON is rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
    }

    #[test]
    fn validations_rejects_a_well_formed_object() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "create",
            "posts",
            "slug",
            "--type",
            "string",
            "--validations",
            r#"{"a":1}"#,
        ])
        .expect_err("a JSON object is not a top-level array");
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
    }

    #[test]
    fn default_value_accepts_a_json_scalar() {
        let args = parse(&[
            "fields",
            "create",
            "posts",
            "slug",
            "--type",
            "string",
            "--default-value",
            "42",
        ]);
        let FieldsCommand::Create { default_value, .. } = args.command else {
            panic!("expected Create");
        };
        assert_eq!(default_value, Some(serde_json::json!(42)));
    }

    #[test]
    fn default_value_accepts_a_json_object() {
        let args = parse(&[
            "fields",
            "create",
            "posts",
            "slug",
            "--type",
            "json",
            "--default-value",
            r#"{"a":1}"#,
        ]);
        let FieldsCommand::Create { default_value, .. } = args.command else {
            panic!("expected Create");
        };
        assert_eq!(default_value, Some(serde_json::json!({"a": 1})));
    }

    #[test]
    fn delete_without_yes_still_parses() {
        let args = parse(&["fields", "delete", "posts", "slug"]);
        assert!(matches!(
            args.command,
            FieldsCommand::Delete { yes: false, .. }
        ));
    }

    #[test]
    fn needs_index_matches_config_sync_rule_for_unique() {
        assert!(needs_index(false, true, "string"));
    }

    #[test]
    fn needs_index_matches_config_sync_rule_for_sortable() {
        assert!(needs_index(true, false, "string"));
    }

    #[test]
    fn needs_index_matches_config_sync_rule_for_relation() {
        assert!(needs_index(false, false, "relation"));
    }

    #[test]
    fn needs_index_is_false_for_a_plain_field() {
        assert!(!needs_index(false, false, "string"));
    }

    #[test]
    fn optional_bool_prefers_no_over_yes() {
        assert_eq!(optional_bool(true, true), Some(false));
    }

    #[test]
    fn optional_bool_yes_only() {
        assert_eq!(optional_bool(true, false), Some(true));
    }

    #[test]
    fn optional_bool_no_only() {
        assert_eq!(optional_bool(false, true), Some(false));
    }

    #[test]
    fn optional_bool_neither() {
        assert_eq!(optional_bool(false, false), None);
    }

    #[test]
    fn patch_string_clear_wins_over_a_value() {
        assert_eq!(patch_string(Some("x".to_owned()), true), Patch::Clear);
    }

    #[test]
    fn patch_string_set_when_value_present() {
        assert_eq!(
            patch_string(Some("x".to_owned()), false),
            Patch::Set("x".to_owned())
        );
    }

    #[test]
    fn patch_string_unchanged_when_neither() {
        assert_eq!(patch_string(None, false), Patch::Unchanged);
    }

    #[test]
    fn patch_value_clear_wins_over_a_value() {
        assert_eq!(patch_value(Some(serde_json::json!(1)), true), Patch::Clear);
    }

    #[test]
    fn patch_value_set_when_value_present() {
        assert_eq!(
            patch_value(Some(serde_json::json!(1)), false),
            Patch::Set(serde_json::json!(1))
        );
    }

    #[test]
    fn patch_value_unchanged_when_neither() {
        assert_eq!(patch_value(None, false), Patch::Unchanged);
    }

    // Built via `from_value` rather than a struct literal with a `chrono`
    // value: this crate has no direct `chrono` dependency (only `db` does),
    // and `FieldRow` already derives `Deserialize`, so a JSON fixture
    // round-trips through the real type. Mirrors `json.rs`'s test module.
    const TIMESTAMP: &str = "2026-08-12T03:04:05Z";
    const NIL_ID: &str = "00000000-0000-0000-0000-000000000000";

    fn sample_field(extra: &Value) -> db::FieldRow {
        let mut base = serde_json::json!({
            "id": NIL_ID,
            "resource_id": NIL_ID,
            "name": "title",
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
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
        });
        base.as_object_mut()
            .expect("object")
            .extend(extra.as_object().expect("object").clone());
        serde_json::from_value(base).expect("deserializes")
    }

    #[test]
    fn identity_orders_pairs() {
        let row = sample_field(&serde_json::json!({}));

        let pairs = identity(&row, "posts");

        let labels: Vec<&str> = pairs.iter().map(|(label, _)| *label).collect();
        assert_eq!(
            labels,
            [
                "id",
                "resource",
                "name",
                "type",
                "required",
                "sortable",
                "searchable",
                "unique"
            ]
        );
    }

    #[test]
    fn identity_omits_every_optional_column_when_absent() {
        let row = sample_field(&serde_json::json!({}));

        let pairs = identity(&row, "posts");

        for optional in [
            "display_name",
            "description",
            "content_type",
            "default_value",
            "enum_values",
            "validations",
            "generated_from",
            "relations",
        ] {
            assert!(
                !pairs.iter().any(|(label, _)| *label == optional),
                "expected {optional} to be absent: {pairs:?}"
            );
        }
    }

    #[test]
    fn identity_includes_present_optional_columns() {
        let row = sample_field(&serde_json::json!({
            "display_name": "Title",
            "description": "The title",
            "content_type": "text/plain",
            "default_value": "hi",
            "enum_values": ["a", "b"],
            "validations": [{"rule": "max_length", "value": 10}],
            "generated_from": {"rule": "slugify", "field": "title"},
            "relations": {"resource": "users", "field": "id", "type": "many-to-one"},
        }));

        let pairs = identity(&row, "posts");
        let by_label: HashMap<&str, &String> =
            pairs.iter().map(|(label, value)| (*label, value)).collect();

        assert_eq!(by_label["display_name"], "Title");
        assert_eq!(by_label["description"], "The title");
        assert_eq!(by_label["content_type"], "text/plain");
        assert_eq!(by_label["default_value"], "\"hi\"");
        assert_eq!(by_label["enum_values"], "a,b");
        assert_eq!(
            by_label["generated_from"],
            r#"{"field":"title","rule":"slugify"}"#
        );
    }

    #[test]
    fn identity_renders_a_jsonb_column_as_compact_json() {
        let row = sample_field(&serde_json::json!({
            "generated_from": {"rule": "slugify", "field": "title"},
        }));

        let pairs = identity(&row, "posts");
        let (_, value) = pairs
            .iter()
            .find(|(label, _)| *label == "generated_from")
            .expect("generated_from present");

        assert!(!value.contains('\n'), "expected compact JSON: {value}");
        assert!(value.starts_with('{') && value.ends_with('}'), "{value}");
    }

    #[test]
    fn render_enum_values_joins_plain_strings_with_commas() {
        let value = serde_json::json!(["a", "b", "c"]);
        assert_eq!(render_enum_values(&value), "a,b,c");
    }

    #[test]
    fn render_enum_values_falls_back_to_json_for_a_non_string_array() {
        let value = serde_json::json!([1, 2, 3]);
        assert_eq!(render_enum_values(&value), "[1,2,3]");
    }

    #[test]
    fn render_enum_values_falls_back_to_json_for_a_non_array() {
        let value = serde_json::json!("not an array");
        assert_eq!(render_enum_values(&value), "\"not an array\"");
    }

    #[test]
    fn a_dropped_index_reads_differently_from_an_untouched_one() {
        assert_eq!(IndexChange::Unchanged(None).note(), "");
        assert_eq!(IndexChange::Dropped.note(), " and dropped its data index");
        assert_eq!(
            IndexChange::Provisioned("idx_posts_data_slug".to_owned()).note(),
            " and provisioned data index `idx_posts_data_slug`"
        );
    }

    #[test]
    fn an_untouched_index_is_still_reported_by_name() {
        // `Unchanged` means no DDL ran, not that the field has no index —
        // reporting `None` there would tell a `--json` caller the index was
        // gone when it is still on the table.
        assert_eq!(IndexChange::Unchanged(None).name(), None);
        assert_eq!(
            IndexChange::Unchanged(Some("idx_posts_data_slug".to_owned())).name(),
            Some("idx_posts_data_slug")
        );
        assert_eq!(IndexChange::Dropped.name(), None);
        assert_eq!(
            IndexChange::Provisioned("idx_posts_data_slug".to_owned()).name(),
            Some("idx_posts_data_slug")
        );
    }

    #[test]
    fn validations_parses_a_json_array_into_its_elements() {
        // A `Vec<Value>` clap field would panic on downcast when read, so
        // this test must actually reach the parsed value, not just assert
        // that malformed input is rejected.
        let args = parse(&[
            "fields",
            "update",
            "posts",
            "title",
            "--validations",
            r#"[{"rule":"max_length","value":10}]"#,
        ]);

        let FieldsCommand::Update { validations, .. } = args.command else {
            panic!("expected an update command");
        };
        assert_eq!(
            array_items(validations.as_ref()),
            Some(vec![serde_json::json!({"rule": "max_length", "value": 10})])
        );
    }

    #[test]
    fn array_items_is_none_when_the_flag_was_absent() {
        assert_eq!(array_items(None), None);
    }

    #[test]
    fn flag_label_reads_as_a_plain_answer_to_its_column() {
        assert_eq!(flag_label(true), "yes");
        assert_eq!(flag_label(false), "no");
    }

    #[test]
    fn index_note_is_empty_when_create_provisioned_nothing() {
        assert_eq!(index_note(None), "");
        assert_eq!(
            index_note(Some("idx_posts_data_slug")),
            " and provisioned data index `idx_posts_data_slug`"
        );
    }
}
