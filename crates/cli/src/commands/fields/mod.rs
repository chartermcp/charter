//! `charter fields` — manage reusable field definitions directly against
//! Postgres, without going through the HTTP API.
//!
//! A definition (`name`, `type`, `display_name`, `description`,
//! `content_type`, `enum_values`, `relations`) is resource-agnostic: the same
//! `title` field can be bound to many resources. Per-resource rules
//! (`required`, `sortable`, `searchable`, `unique`, `default_value`,
//! `validations`, `generated_from`) — and the physical data-key index some of
//! those provision — live on the binding, managed by `charter resources
//! attach`/`update-field`/`detach`.
//!
//! CLI-only, like `charter resources`: no HTTP route grants this. `--json`
//! is available on every subcommand so an AI agent driving this from a shell
//! gets structured output instead of columns.

mod errors;
mod json;

use std::io::{BufRead, Write};
use std::sync::Arc;

use crate::prompt::Select;
use kernel::types::Patch;
use serde_json::Value;
use uuid::Uuid;

use crate::{interactive, output};

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter fields create
  charter fields ls
  charter fields ls --json
  charter fields view title
  charter fields create slug --type string
  charter fields update slug --display-name Slug
  charter fields delete slug --yes";

/// Manage reusable field definitions
///
/// A field definition is resource-agnostic: `charter resources attach` binds
/// one onto a resource with that resource's own rules. This talks to
/// Postgres directly, the same way `charter resources` does, rather than
/// through the HTTP metadata API.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct FieldsArgs {
    #[command(subcommand)]
    command: FieldsCommand,
}

#[derive(clap::Subcommand, Debug)]
enum FieldsCommand {
    /// List every field definition
    #[command(name = "ls", alias = "list")]
    List,

    /// Show one field definition
    #[command(alias = "show")]
    View {
        /// Field id or name
        field: String,
    },

    /// Create a field definition
    ///
    /// A new definition is not bound to any resource yet: run `charter
    /// resources attach <resource> <name>` next to make it usable there.
    ///
    /// Omit the name or type on a terminal and this asks for every value it
    /// wasn't given. Under `--json`, or when stdin isn't a terminal, a
    /// missing one is an error instead.
    Create {
        /// Name: a letter or underscore, then letters, digits, or underscores
        ///
        /// Cannot be one of a row's own columns (`id`, `created_at`,
        /// `updated_at`, `deleted_at`, `data`) — such a field is stored but
        /// never read back. Omit it to be prompted.
        name: Option<String>,

        /// Field type, e.g. string, number, boolean, datetime, timestamp,
        /// json, uuid, text, enum, relation
        ///
        /// Omit it to pick from a list.
        #[arg(long)]
        r#type: Option<String>,

        /// Human-readable label shown in place of the field name
        #[arg(long)]
        display_name: Option<String>,

        /// Optional human description
        #[arg(long)]
        description: Option<String>,

        /// MIME type hint for the field's value
        #[arg(long)]
        content_type: Option<String>,

        /// Allowed values for an `enum` field; repeat or separate with commas
        #[arg(long, value_delimiter = ',')]
        enum_values: Vec<String>,

        /// Relation config for a `relation` field, as a JSON object
        #[arg(long, value_parser = crate::flags::json_value)]
        relations: Option<Value>,
    },

    /// Update a field definition
    ///
    /// The field's name can't be changed here — there is no `--name` flag.
    /// Changing `--type` is refused while the field is bound to any
    /// resource: detach it everywhere first.
    Update {
        /// Field id or name
        field: String,

        /// Field type, e.g. string, number, boolean, datetime, timestamp,
        /// json, uuid, text, enum, relation
        #[arg(long)]
        r#type: Option<String>,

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

        /// Set the allowed values for an `enum` field; repeat or separate
        /// with commas
        #[arg(long, value_delimiter = ',')]
        enum_values: Vec<String>,

        /// Set the relation config for a `relation` field, as a JSON object
        #[arg(long, value_parser = crate::flags::json_value, conflicts_with = "clear_relations")]
        relations: Option<Value>,

        /// Clear the relation config back to none
        #[arg(long)]
        clear_relations: bool,
    },

    /// Delete a field definition
    ///
    /// Refused without --yes, and refused while the field is still bound to
    /// any resource — detach it everywhere first. Existing rows keep the key
    /// in their `data` column either way; nothing in this codebase strips it.
    Delete {
        /// Field id or name
        field: String,

        /// Confirm the deletion without prompting
        #[arg(long)]
        yes: bool,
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
                "`fields delete` permanently removes the field definition",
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
            let options = kernel::db::ConnectOptions::new(database_url);
            let pool = kernel::db::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
            let db = kernel::db::database_for_pool(&pool, otel::noop());
            let activity = crate::audit::for_pool(&pool, self.command.audit_id());
            let registry = kernel::registry::Fields::new(Arc::clone(&db)).with_activity(activity);
            // `kernel::db::Fields` has `get_by_name()`, which `kernel::registry::Fields`
            // doesn't expose; used to resolve a field given as a name rather
            // than a uuid.
            let finder = kernel::db::Fields::new(db);

            match &self.command {
                FieldsCommand::List => handle_list(&registry, ctx.json).await,

                FieldsCommand::View { field } => handle_view(&finder, ctx.json, field).await,

                FieldsCommand::Create {
                    name,
                    r#type,
                    display_name,
                    description,
                    content_type,
                    enum_values,
                    relations,
                } => {
                    let given = Partial {
                        name: name.clone(),
                        field_type: r#type.clone(),
                        enum_values: (!enum_values.is_empty()).then(|| enum_values.clone()),
                    };
                    let answers = resolve_answers(given, ctx.json, relations.is_some())?;

                    let input = kernel::types::CreateFieldInput {
                        name: answers.name,
                        field_type: answers.field_type,
                        display_name: display_name.clone(),
                        description: description.clone(),
                        content_type: content_type.clone(),
                        enum_values: answers.enum_values,
                        relations: relations.clone(),
                    };
                    handle_create(&registry, ctx.json, input).await
                }

                FieldsCommand::Update {
                    field,
                    r#type,
                    display_name,
                    clear_display_name,
                    description,
                    clear_description,
                    content_type,
                    clear_content_type,
                    enum_values,
                    relations,
                    clear_relations,
                } => {
                    let target = require_field(&finder, field).await?;
                    let input = kernel::types::UpdateFieldInput {
                        field_type: r#type.clone(),
                        display_name: patch_string(display_name.clone(), *clear_display_name),
                        description: patch_string(description.clone(), *clear_description),
                        content_type: patch_string(content_type.clone(), *clear_content_type),
                        enum_values: (!enum_values.is_empty()).then(|| enum_values.clone()),
                        relations: patch_value(relations.clone(), *clear_relations),
                    };
                    handle_update(&registry, ctx.json, target, input).await
                }

                FieldsCommand::Delete { field, .. } => {
                    let target = require_field(&finder, field).await?;
                    handle_delete(&registry, ctx.json, target).await
                }
            }
        })
    }
}

impl FieldsCommand {
    /// Ledger subject id for this invocation. Reads never append.
    const fn audit_id(&self) -> &'static str {
        match self {
            Self::List => "fields ls",
            Self::View { .. } => "fields view",
            Self::Create { .. } => "fields create",
            Self::Update { .. } => "fields update",
            Self::Delete { .. } => "fields delete",
        }
    }

    /// The first `create` argument that wasn't given, for the pre-flight guard.
    fn missing_arg(&self) -> Option<&'static str> {
        let Self::Create { name, r#type, .. } = self else {
            return None;
        };
        Partial {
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
    name: Option<String>,
    field_type: Option<String>,
    enum_values: Option<Vec<String>>,
}

/// Every value `handle_create` needs, however it was obtained.
#[derive(Debug, PartialEq, Eq)]
struct Answers {
    name: String,
    field_type: String,
    enum_values: Option<Vec<String>>,
}

impl Partial {
    /// `Ok` when the command line named a name and a type, so nothing needs
    /// asking; `Err(self)` hands the partial back to prompt on.
    fn complete(self) -> Result<Answers, Self> {
        let (Some(name), Some(field_type)) = (self.name.as_deref(), self.field_type.as_deref())
        else {
            return Err(self);
        };
        Ok(Answers {
            name: name.to_owned(),
            field_type: field_type.to_owned(),
            enum_values: self.enum_values,
        })
    }

    /// The first absent required argument, named the way its help text does.
    const fn missing_arg(&self) -> &'static str {
        if self.name.is_none() {
            "NAME"
        } else {
            "--type"
        }
    }

    /// Ask for everything the command line didn't supply.
    fn prompt(
        self,
        relations_given: bool,
        menus: interactive::Menus,
        reader: &mut dyn BufRead,
        writer: &mut dyn Write,
    ) -> crate::Result<Answers> {
        let name = match self.name {
            Some(given) => given,
            None => interactive::ask(interactive::field_name("Field name"), reader, writer)?,
        };

        let field_type = match self.field_type {
            Some(given) => given,
            None => interactive::select(
                Select::new("Field type", kernel::types::FieldType::ALL.iter().copied()).default(0),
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

        Ok(Answers {
            name,
            field_type,
            enum_values,
        })
    }
}

/// The `create` values, taken from the command line or asked for.
fn resolve_answers(given: Partial, json: bool, relations_given: bool) -> crate::Result<Answers> {
    match given.complete() {
        Ok(answers) => Ok(answers),
        Err(given) if interactive::available(json) => {
            let (mut reader, mut writer) = interactive::streams();
            given.prompt(
                relations_given,
                interactive::Menus::detect(),
                &mut reader,
                &mut writer,
            )
        }
        Err(given) => Err(interactive::missing(given.missing_arg(), json)),
    }
}

/// An `enum` field with no values is rejected by the registry, so keep asking
/// until there is at least one.
fn prompt_enum_values(
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<Vec<String>> {
    let answer = interactive::ask(
        crate::prompt::Ask::text("Allowed values, comma-separated").validate(|value: &String| {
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

async fn handle_list(registry: &kernel::registry::Fields, json: bool) -> crate::Result<()> {
    let rows = registry
        .list()
        .await
        .map_err(errors::render_registry_error)?;

    if json {
        return crate::json::print(&rows);
    }
    if rows.is_empty() {
        output::status(format_args!("No fields."))?;
        return Ok(());
    }

    let table_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| vec![row.name.clone(), row.field_type.clone()])
        .collect();
    crate::table::render(&["NAME", "TYPE"], &table_rows)
}

async fn handle_view(finder: &kernel::db::Fields, json: bool, field: &str) -> crate::Result<()> {
    let target = require_field(finder, field).await?;

    if json {
        return crate::json::print(&target);
    }
    crate::table::key_values(&identity(&target))
}

async fn handle_create(
    registry: &kernel::registry::Fields,
    json: bool,
    input: kernel::types::CreateFieldInput,
) -> crate::Result<()> {
    let row = registry
        .create(input)
        .await
        .map_err(errors::render_registry_error)?;

    note(
        json,
        format_args!(
            "Created field `{}`. Bind it to a resource with `charter resources attach <resource> \
             {}`.",
            row.name, row.name,
        ),
    )?;
    if json {
        crate::json::print(&row)
    } else {
        crate::table::record_or_id(&identity(&row), &row.id.to_string())
    }
}

async fn handle_update(
    registry: &kernel::registry::Fields,
    json: bool,
    target: kernel::db::FieldRow,
    input: kernel::types::UpdateFieldInput,
) -> crate::Result<()> {
    let updated = registry
        .update(target.id, input)
        .await
        .map_err(errors::render_registry_error)?
        .ok_or_else(|| {
            crate::CliError::new(
                crate::Code::RegistryConcurrentModification,
                format!(
                    "field `{}` was deleted by something else while this command ran",
                    target.name
                ),
            )
            .with_step("Re-run the command to see the current state.")
        })?;

    note(json, format_args!("Updated field `{}`.", target.name))?;
    if json {
        crate::json::print(&updated)?;
    } else {
        crate::table::record_if_tty(&identity(&updated))?;
    }
    Ok(())
}

async fn handle_delete(
    registry: &kernel::registry::Fields,
    json: bool,
    target: kernel::db::FieldRow,
) -> crate::Result<()> {
    let deleted = registry
        .delete(target.id)
        .await
        .map_err(errors::render_registry_error)?;
    if !deleted {
        return Err(crate::CliError::new(
            crate::Code::RegistryConcurrentModification,
            format!(
                "field `{}` was deleted by something else while this command ran",
                target.name
            ),
        )
        .with_step("Re-run the command to see the current state."));
    }

    note(
        json,
        format_args!(
            "Deleted field `{}`. Existing rows keep the key in their `data` column; nothing \
             strips it automatically.",
            target.name,
        ),
    )?;
    if json {
        crate::json::print(&json::FieldDeleted {
            id: target.id,
            name: &target.name,
        })?;
    }
    Ok(())
}

/// Resolve `field` (a UUID or a field name) to its row, turning "no match"
/// into a clear CLI error rather than a silent no-op.
async fn require_field(
    finder: &kernel::db::Fields,
    field: &str,
) -> crate::Result<kernel::db::FieldRow> {
    let found = if let Ok(id) = Uuid::parse_str(field) {
        finder.get(id).await.map_err(crate::CliError::from)?
    } else {
        finder
            .get_by_name(field)
            .await
            .map_err(crate::CliError::from)?
    };
    found.ok_or_else(|| {
        crate::CliError::not_found(format!("no field named `{field}`"), "charter fields ls")
    })
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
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

/// The label/value pairs describing a field definition, shared by every
/// subcommand that renders one.
fn identity(row: &kernel::db::FieldRow) -> Vec<(&'static str, String)> {
    let mut pairs = vec![
        ("id", row.id.to_string()),
        ("name", row.name.clone()),
        ("type", row.field_type.clone()),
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
    if let Some(v) = &row.enum_values {
        pairs.push(("enum_values", super::field_index::render_enum_values(v)));
    }
    if let Some(v) = &row.relations {
        pairs.push(("relations", v.to_string()));
    }
    pairs
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use clap::Parser;

    use super::*;

    fn input(text: &str) -> Cursor<Vec<u8>> {
        Cursor::new(text.as_bytes().to_vec())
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
    fn display_name_and_clear_display_name_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "update",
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
            "slug",
            "--content-type",
            "text/plain",
            "--clear-content-type",
        ])
        .expect_err("--content-type and --clear-content-type conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn relations_and_clear_relations_conflict() {
        let err = OnlyFields::try_parse_from([
            "fields",
            "update",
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
        let args = parse(&["fields", "show", "slug"]);
        assert!(matches!(
            args.command,
            FieldsCommand::View { field } if field == "slug"
        ));
    }

    #[test]
    fn create_parses_bare_so_every_value_can_be_prompted_for() {
        let args = parse(&["fields", "create"]);

        assert!(matches!(
            args.command,
            FieldsCommand::Create {
                name: None,
                r#type: None,
                ..
            }
        ));
    }

    #[test]
    fn create_parses_with_a_name_but_no_type() {
        let args = parse(&["fields", "create", "slug"]);

        assert!(matches!(
            args.command,
            FieldsCommand::Create { r#type: None, .. }
        ));
    }

    #[test]
    fn the_preflight_guard_names_the_first_missing_create_arg() {
        let args = parse(&["fields", "create", "slug"]);

        assert_eq!(args.command.missing_arg(), Some("--type"));
    }

    #[test]
    fn the_preflight_guard_passes_a_complete_create() {
        let args = parse(&["fields", "create", "slug", "--type", "string"]);

        assert_eq!(args.command.missing_arg(), None);
    }

    #[test]
    fn the_preflight_guard_ignores_other_subcommands() {
        assert_eq!(parse(&["fields", "list"]).command.missing_arg(), None);
    }

    #[test]
    fn a_complete_command_line_needs_no_prompting() {
        let given = Partial {
            name: Some("slug".to_owned()),
            field_type: Some("string".to_owned()),
            ..Partial::default()
        };

        let answers = given.complete().expect("nothing left to ask");

        assert_eq!(answers.name, "slug");
    }

    #[test]
    fn missing_arg_names_the_first_absent_one() {
        assert_eq!(Partial::default().missing_arg(), "NAME");
        assert_eq!(
            Partial {
                name: Some("slug".to_owned()),
                ..Partial::default()
            }
            .missing_arg(),
            "--type"
        );
    }

    #[test]
    fn the_wizard_picks_the_type_from_its_list() {
        let mut out = Vec::new();

        // name, type 1 (string).
        let answers = Partial::default()
            .prompt(false, NUMBERED, &mut input("slug\n1\n"), &mut out)
            .unwrap();

        assert_eq!(answers.name, "slug");
        assert_eq!(answers.field_type, "string");
        assert_eq!(answers.enum_values, None);
        let printed = String::from_utf8(out).unwrap();
        assert!(printed.contains("1 - string"), "{printed}");
    }

    #[test]
    fn the_wizard_asks_an_enum_field_for_its_values() {
        let mut out = Vec::new();

        // Type 9 is `enum`.
        let answers = Partial::default()
            .prompt(
                false,
                NUMBERED,
                &mut input("status\n9\ndraft, live\n"),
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
                false,
                NUMBERED,
                &mut input("status\n9\n,\ndraft\n"),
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
            .prompt(false, NUMBERED, &mut input("author\n10\n"), &mut out)
            .expect_err("relations is JSON, not a line prompt");

        assert!(err.to_string().contains("--relations"), "{err}");
    }

    #[test]
    fn the_wizard_skips_a_relation_check_when_relations_was_given() {
        let mut out = Vec::new();

        let answers = Partial::default()
            .prompt(true, NUMBERED, &mut input("author\n10\n"), &mut out)
            .unwrap();

        assert_eq!(answers.field_type, "relation");
    }

    #[test]
    fn ls_is_the_canonical_name_for_list() {
        assert!(matches!(
            parse(&["fields", "ls"]).command,
            FieldsCommand::List
        ));
    }

    #[test]
    fn list_still_works_as_an_alias_for_ls() {
        assert!(matches!(
            parse(&["fields", "list"]).command,
            FieldsCommand::List
        ));
    }

    #[test]
    fn enum_values_accepts_comma_separated_and_repeated_forms_together() {
        let args = parse(&[
            "fields",
            "create",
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
    fn delete_without_yes_still_parses() {
        let args = parse(&["fields", "delete", "slug"]);
        assert!(matches!(
            args.command,
            FieldsCommand::Delete { yes: false, .. }
        ));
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

    fn sample_field(extra: &Value) -> kernel::db::FieldRow {
        let mut base = serde_json::json!({
            "id": NIL_ID,
            "name": "title",
            "field_type": "string",
            "display_name": null,
            "description": null,
            "content_type": null,
            "enum_values": null,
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

        let pairs = identity(&row);

        let labels: Vec<&str> = pairs.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, ["id", "name", "type"]);
    }

    #[test]
    fn identity_omits_every_optional_column_when_absent() {
        let row = sample_field(&serde_json::json!({}));

        let pairs = identity(&row);

        for optional in [
            "display_name",
            "description",
            "content_type",
            "enum_values",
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
            "enum_values": ["a", "b"],
            "relations": {"resource": "users", "field": "id", "type": "many-to-one"},
        }));

        let pairs = identity(&row);
        let by_label: std::collections::HashMap<&str, &String> =
            pairs.iter().map(|(label, value)| (*label, value)).collect();

        assert_eq!(by_label["display_name"], "Title");
        assert_eq!(by_label["description"], "The title");
        assert_eq!(by_label["content_type"], "text/plain");
        assert_eq!(by_label["enum_values"], "a,b");
    }
}
