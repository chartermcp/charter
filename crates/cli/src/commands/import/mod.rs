//! `charter import` — put a configuration file, an Excel workbook, or a CSV
//! file into the registry.
//!
//! `config` applies a hand-written registry file. `excel` and `csv` infer
//! resources and fields from a spreadsheet instead, and with `--data` also
//! queue the file's rows for loading.
//!
//! All three report what they would import and write nothing until `--apply`
//! says to.

mod infer;
mod json;
mod load;

use std::path::{Path, PathBuf};

use csv_import::PreviewReport;
use infer::Inferred;

use crate::{output, table};

/// Example invocations appended to the end of the long help output.
const EXAMPLES: &str = "\
Examples:
  charter import config --path examples/config.yaml
  charter import config --path examples/config.yaml --apply
  charter import config --path examples/config.yaml --apply --prune --yes
  CHARTER_CONFIG_PATH=./charter.yaml charter import config --apply
  charter import excel --path ./sales.xlsx
  charter import excel --path ./sales.xlsx --data
  charter import excel --path ./sales.xlsx --sheet Orders --resource orders --apply --data
  charter import csv --path ./people.csv --apply --data
  charter work --queue imports";

/// Closing line of every dry run, so the way forward reads the same whichever
/// subcommand printed the report.
const DRY_RUN_FOOTER: &str = "Nothing was written. Re-run with --apply to import this.";

/// Closing line of a config dry run: --apply is an upsert, not a sync.
const CONFIG_DRY_RUN_FOOTER: &str = "\
Nothing was written. Re-run with --apply to upsert these rows; rows in the \
database missing from the file are left alone unless you also pass --prune --yes.";

/// Import a configuration file or a spreadsheet into the database
///
/// `config` upserts a YAML or TOML registry file. `excel` and `csv` read a
/// spreadsheet instead, creating one resource per sheet (or per CSV file) with
/// a field per column, and with --data loading the file's rows too.
///
/// Every subcommand reports what it would import and writes nothing until you
/// pass --apply. Spreadsheet dry runs need no database; config previews a live
/// diff against the one named by DATABASE_URL. --apply talks to that database.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ImportArgs {
    #[command(subcommand)]
    command: ImportCommand,
}

#[derive(clap::Subcommand, Debug)]
enum ImportCommand {
    /// Import a YAML or TOML configuration file
    ///
    /// Reads a file describing resources, fields, permissions, and webhooks,
    /// applies the database schema if it isn't already there, then upserts
    /// those definitions. Rows in the database but missing from the file are
    /// left alone: this is an upsert, not a sync, and does not delete.
    ///
    /// Re-running with an edited file creates or updates the rows the file
    /// names. Removing a resource, field, permission, or webhook from the
    /// file does not take it off the live API unless you also pass --prune.
    ///
    /// Reports a live diff against the database (created / updated /
    /// unchanged / would-remain) and writes nothing unless --apply is given.
    Config {
        /// Path to the YAML or TOML configuration file
        // `path` has no default, but clap treats an env value as satisfying a
        // required arg — with CHARTER_CONFIG_PATH set, `charter import config`
        // runs with no arguments at all.
        #[arg(long, value_name = "PATH", env = "CHARTER_CONFIG_PATH")]
        path: PathBuf,

        /// Upsert the definitions, instead of only reporting them
        ///
        /// Without it the file is compared to the live database and nothing
        /// is written. With it, rows named in the file are created or
        /// updated; rows missing from the file stay live unless --prune is
        /// also given.
        #[arg(long)]
        apply: bool,

        /// Delete live rows that the file does not name
        ///
        /// Off by default. Only with --apply. Deletes resources, fields,
        /// permissions, and webhooks present in the database but missing
        /// from the file. Requires --yes. Deleting a resource also drops
        /// its data table.
        #[arg(long, requires = "apply")]
        prune: bool,

        /// Confirm --prune without prompting
        #[arg(long)]
        yes: bool,
    },

    /// Create resources and fields from a spreadsheet's sheets
    ///
    /// Every sheet becomes a resource named after the sheet, and every column
    /// in its first row becomes a field, typed from the values below it.
    ///
    /// Reports what it would create and writes nothing unless --apply is
    /// given.
    Excel {
        /// Path to the .xlsx, .xls, .xlsb, or .ods workbook
        #[arg(long, value_name = "PATH")]
        path: PathBuf,

        /// Only this sheet [default: every sheet]
        #[arg(long, value_name = "NAME")]
        sheet: Option<String>,

        /// Resource name to use instead of the slugified sheet name
        #[arg(long, value_name = "NAME", requires = "sheet")]
        resource: Option<String>,

        /// Create the resources and fields, instead of only reporting them
        ///
        /// Without it nothing is written and no database is needed, so you
        /// can check what a spreadsheet would produce before committing to
        /// it.
        #[arg(long)]
        apply: bool,

        /// Bring the sheet's rows into scope as well as its columns
        ///
        /// On its own, reports how the rows measure up against the inferred
        /// fields. With --apply, the rows are validated, staged, and queued;
        /// they land once a worker runs (charter work). Permission checks are
        /// not applied — a CLI import has no user to check against.
        #[arg(long)]
        data: bool,
    },

    /// Create a resource and fields from a CSV file's header row
    ///
    /// Every column becomes a string field: a CSV carries no type
    /// information.
    ///
    /// Reports what it would create and writes nothing unless --apply is
    /// given.
    Csv {
        /// Path to the CSV file
        #[arg(long, value_name = "PATH")]
        path: PathBuf,

        /// Resource name to use instead of the slugified file name
        #[arg(long, value_name = "NAME")]
        resource: Option<String>,

        /// Create the resource and its fields, instead of only reporting them
        ///
        /// Without it nothing is written and no database is needed, so you
        /// can check what a file would produce before committing to it.
        #[arg(long)]
        apply: bool,

        /// Bring the file's rows into scope as well as its columns
        ///
        /// On its own, reports how the rows measure up against the inferred
        /// fields. With --apply, the rows are validated, staged, and queued;
        /// they land once a worker runs (charter work). Permission checks are
        /// not applied — a CLI import has no user to check against.
        #[arg(long)]
        data: bool,
    },
}
impl ImportArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        match &self.command {
            ImportCommand::Config {
                path,
                apply,
                prune,
                yes,
            } => Self::handle_config(ctx, path, *apply, *prune, *yes),

            ImportCommand::Excel {
                path,
                sheet,
                resource,
                apply,
                data,
            } => {
                let inferred = infer::from_excel(path, sheet.as_deref(), resource.as_deref())?;
                Self::handle_spreadsheet(ctx, path, &inferred, *apply, *data)
            }

            ImportCommand::Csv {
                path,
                resource,
                apply,
                data,
            } => {
                let inferred = infer::from_csv(path, resource.as_deref())?;
                Self::handle_spreadsheet(ctx, path, &inferred, *apply, *data)
            }
        }
    }

    fn handle_config(
        ctx: &crate::Ctx,
        path: &Path,
        apply: bool,
        prune: bool,
        yes: bool,
    ) -> crate::Result<()> {
        let Some(path_str) = path.to_str() else {
            return Err(crate::CliError::new(
                crate::Code::FileInvalidPath,
                format!("path is not valid UTF-8: {}", path.display()),
            ));
        };

        let cfg = kernel::registry_config::from_path(path_str).map_err(|e| {
            crate::CliError::new(
                crate::Code::ConfigInvalidFile,
                format!("could not load the config at {path_str}"),
            )
            .with_detail(e.to_string())
        })?;
        check_resource_references(&cfg)?;

        // Same guard as `resources delete`: never prompts, so this is safe
        // for scripts and agents. clap already requires --apply with --prune.
        if prune && !yes {
            return Err(crate::CliError::new(
                crate::Code::ArgsConfirmationRequired,
                "--prune deletes registry rows that the file does not name; deleting a \
                 resource also drops its data table",
            )
            .with_step("Re-run with `--yes` to confirm."));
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

            let store =
                kernel::registry_config::Store::new(pool.clone()).with_telemetry(ctx.telemetry());

            if !apply {
                let live = match store.export().await {
                    Ok(live) => live,
                    Err(err) if err.is_undefined_table() => {
                        kernel::registry_config::Config::default()
                    }
                    Err(err) => {
                        return Err(crate::CliError::new(
                            crate::Code::DbQueryFailed,
                            "could not read the live registry",
                        )
                        .with_detail(err.to_string()));
                    }
                };
                return Self::render_config_preview(ctx, path_str, &cfg, &live);
            }

            kernel::db::migrate(&pool)
                .await
                .map_err(crate::CliError::from)?;

            // Status, not result: confirms a precondition, not the thing
            // `import` was invoked to produce.
            output::status(format_args!("Database schema initialized"))?;
            let imported = store.import(&cfg).await.map_err(|e| {
                crate::CliError::new(
                    crate::Code::ConfigInvalidFile,
                    "could not apply the configuration",
                )
                .with_detail(e.to_string())
            })?;

            let deleted = if prune {
                Some(store.prune(&cfg).await.map_err(|e| {
                    crate::CliError::new(
                        crate::Code::ConfigInvalidFile,
                        "could not prune rows missing from the file",
                    )
                    .with_detail(e.to_string())
                })?)
            } else {
                None
            };

            Self::render_config_applied(ctx, path_str, &imported, deleted.as_ref())
        })
    }

    fn render_config_preview(
        ctx: &crate::Ctx,
        path: &str,
        cfg: &kernel::registry_config::Config,
        live: &kernel::registry_config::Config,
    ) -> crate::Result<()> {
        let plan = kernel::registry_config::diff(cfg, live);
        let totals = plan.totals();

        if ctx.json {
            return crate::json::print(&json::ConfigPreview {
                path,
                created: totals.created,
                updated: totals.updated,
                unchanged: totals.unchanged,
                would_remain: totals.would_remain,
                resources: json::KindDiff::from_counts(plan.resource_counts()),
                fields: json::KindDiff::from_counts(plan.field_counts()),
                bindings: json::KindDiff::from_counts(plan.binding_counts()),
                permissions: json::KindDiff::from_counts(plan.permission_counts()),
                webhooks: json::KindDiff::from_counts(plan.webhook_counts()),
                config: cfg,
            });
        }

        table::key_values(&[
            ("SOURCE", path.to_owned()),
            ("CREATED", totals.created.to_string()),
            ("UPDATED", totals.updated.to_string()),
            ("UNCHANGED", totals.unchanged.to_string()),
            ("WOULD-REMAIN", totals.would_remain.to_string()),
        ])?;

        let resources: Vec<Vec<String>> = plan
            .resources
            .iter()
            .map(|entry| {
                let source = if entry.change == kernel::registry_config::Change::WouldRemain {
                    live
                } else {
                    cfg
                };
                let resource = source.resources.iter().find(|r| r.name == entry.name);
                vec![
                    entry.name.clone(),
                    entry.change.as_str().to_owned(),
                    resource
                        .map(|r| r.fields.len())
                        .unwrap_or_default()
                        .to_string(),
                    source
                        .permissions
                        .iter()
                        .filter(|p| p.resource_name == entry.name)
                        .count()
                        .to_string(),
                    resource.map(|r| state(r.enabled)).unwrap_or_default(),
                ]
            })
            .collect();
        table::section(
            "Resources",
            &["NAME", "CHANGE", "FIELDS", "PERMISSIONS", "STATE"],
            &resources,
            "resource",
            "resources",
        )?;

        let fields: Vec<Vec<String>> = plan
            .fields
            .iter()
            .map(|entry| vec![entry.name.clone(), entry.change.as_str().to_owned()])
            .collect();
        table::section("Fields", &["NAME", "CHANGE"], &fields, "field", "fields")?;

        let bindings: Vec<Vec<String>> = plan
            .bindings
            .iter()
            .map(|entry| {
                vec![
                    entry.resource_name.clone(),
                    entry.field.clone(),
                    entry.change.as_str().to_owned(),
                ]
            })
            .collect();
        table::section(
            "Bindings",
            &["RESOURCE", "FIELD", "CHANGE"],
            &bindings,
            "binding",
            "bindings",
        )?;

        let webhooks: Vec<Vec<String>> = plan
            .webhooks
            .iter()
            .map(|entry| {
                let source = if entry.change == kernel::registry_config::Change::WouldRemain {
                    live
                } else {
                    cfg
                };
                let webhook = source.webhooks.iter().find(|w| w.name == entry.name);
                vec![
                    entry.name.clone(),
                    entry.change.as_str().to_owned(),
                    webhook.map(|w| w.event_pattern.clone()).unwrap_or_default(),
                    webhook.map(|w| state(w.enabled)).unwrap_or_default(),
                ]
            })
            .collect();
        table::section(
            "Webhooks",
            &["NAME", "CHANGE", "EVENT", "STATE"],
            &webhooks,
            "webhook",
            "webhooks",
        )?;

        let orphans: Vec<Vec<String>> = plan
            .resources
            .iter()
            .filter(|e| e.change == kernel::registry_config::Change::WouldRemain)
            .map(|e| vec!["resource".to_owned(), e.name.clone()])
            .chain(
                plan.fields
                    .iter()
                    .filter(|e| e.change == kernel::registry_config::Change::WouldRemain)
                    .map(|e| vec!["field".to_owned(), e.name.clone()]),
            )
            .chain(
                plan.bindings
                    .iter()
                    .filter(|e| e.change == kernel::registry_config::Change::WouldRemain)
                    .map(|e| vec!["binding".to_owned(), e.label()]),
            )
            .chain(
                plan.permissions
                    .iter()
                    .filter(|e| e.change == kernel::registry_config::Change::WouldRemain)
                    .map(|e| vec!["permission".to_owned(), e.label()]),
            )
            .chain(
                plan.webhooks
                    .iter()
                    .filter(|e| e.change == kernel::registry_config::Change::WouldRemain)
                    .map(|e| vec!["webhook".to_owned(), e.name.clone()]),
            )
            .collect();
        if !orphans.is_empty() {
            table::section("Would remain", &["KIND", "NAME"], &orphans, "row", "rows")?;
        }

        output::status(format_args!("{CONFIG_DRY_RUN_FOOTER}"))
    }

    fn render_config_applied(
        ctx: &crate::Ctx,
        path: &str,
        imported: &kernel::registry_config::ImportReport,
        deleted: Option<&kernel::registry_config::PruneReport>,
    ) -> crate::Result<()> {
        let totals = imported.totals();
        if ctx.json {
            return crate::json::print(&json::ConfigImported {
                path,
                created: totals.created,
                updated: totals.updated,
                unchanged: totals.unchanged,
                deleted: deleted.map(kernel::registry_config::PruneReport::total),
            });
        }

        let deleted_line = deleted.map_or_else(String::new, |report| {
            format!("\n\t{} deleted", report.total())
        });
        output::result(format_args!(
            "Imported the following:\n\t{} created\n\t{} updated\n\t{} unchanged{deleted_line}\nFrom {path}",
            totals.created, totals.updated, totals.unchanged,
        ))
    }

    fn handle_spreadsheet(
        ctx: &crate::Ctx,
        path: &Path,
        inferred: &[Inferred],
        apply: bool,
        data: bool,
    ) -> crate::Result<()> {
        // Checked before the connection, mirroring `resources`' guards: the
        // default dry run reads the file and nothing else, so it works with no
        // database configured at all.
        if !apply {
            return Self::render_preview(ctx, path, inferred, data);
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

            kernel::db::migrate(&pool)
                .await
                .map_err(crate::CliError::from)?;
            output::status(format_args!("Database schema initialized"))?;

            let cfg = infer::to_config(inferred);
            kernel::registry_config::Store::new(pool.clone())
                .with_telemetry(ctx.telemetry())
                .import(&cfg)
                .await
                .map_err(|e| {
                    crate::CliError::new(
                        crate::Code::ConfigInvalidFile,
                        "could not apply the inferred configuration",
                    )
                    .with_detail(e.to_string())
                })?;

            // After the import above, so the data tables the rows go into
            // exist.
            let mut staged = Vec::new();
            if data {
                for item in inferred {
                    let parsed = item.rows()?;
                    let one = load::stage(&pool, &ctx.telemetry(), item.name(), &parsed).await?;
                    staged.push((item.name(), one));
                }
            }

            Self::report_applied(ctx, path, inferred, &cfg, &staged)
        })
    }

    fn report_applied(
        ctx: &crate::Ctx,
        path: &Path,
        inferred: &[Inferred],
        cfg: &kernel::registry_config::Config,
        staged: &[(&str, load::Staged)],
    ) -> crate::Result<()> {
        if ctx.json {
            return crate::json::print(&json::Applied {
                path: path.display().to_string(),
                resources: inferred.iter().map(Inferred::name).collect(),
                fields: cfg.fields.len(),
                imports: staged
                    .iter()
                    .map(|(resource, s)| json::Staged {
                        resource,
                        import_id: s.import_id,
                        batch_id: s.batch_id,
                        total_rows: s.total_rows,
                        batch_count: s.batch_count,
                    })
                    .collect(),
            });
        }

        let names: Vec<&str> = inferred.iter().map(Inferred::name).collect();
        output::result(format_args!(
            "Imported the following:\n\t{} resource(s): {}\n\t{} field(s)\nFrom {}",
            names.len(),
            names.join(", "),
            cfg.fields.len(),
            path.display(),
        ))?;

        for (resource, one) in staged {
            table::key_values(&[
                ("RESOURCE", (*resource).to_owned()),
                ("IMPORT ID", one.import_id.to_string()),
                ("BATCH ID", one.batch_id.to_string()),
                ("TOTAL ROWS", one.total_rows.to_string()),
                ("BATCHES", one.batch_count.to_string()),
            ])?;
        }

        if !staged.is_empty() {
            output::warn(format_args!(
                "Rows are queued, not inserted: run `charter work` to drain the imports queue.",
            ))?;
        }

        Ok(())
    }

    fn render_preview(
        ctx: &crate::Ctx,
        path: &Path,
        inferred: &[Inferred],
        data: bool,
    ) -> crate::Result<()> {
        let reports: Vec<Option<PreviewReport>> = inferred
            .iter()
            .map(|item| {
                if !data {
                    return Ok(None);
                }
                let parsed = item.rows()?;
                let specs: Vec<_> = item.fields.iter().map(infer::field_spec).collect();
                Ok(Some(csv_import::preview_with(&parsed, &specs)))
            })
            .collect::<crate::Result<_>>()?;

        if ctx.json {
            let cfg = infer::to_config(inferred);
            return crate::json::print(&json::Preview {
                path: path.display().to_string(),
                config: &cfg,
                resources: inferred
                    .iter()
                    .zip(&reports)
                    .map(|(item, report)| json::ResourcePreview {
                        resource: item.name(),
                        source: item.origin.label(),
                        fields: json::fields_of(item),
                        data: report.as_ref().map(json::data_of),
                    })
                    .collect(),
            });
        }

        for (item, report) in inferred.iter().zip(&reports) {
            table::key_values(&[
                ("RESOURCE", item.name().to_owned()),
                ("SOURCE", item.origin.label()),
                ("FIELDS", item.fields.len().to_string()),
            ])?;

            let rows: Vec<Vec<String>> = item
                .fields
                .iter()
                .map(|f| {
                    vec![
                        f.field.name.clone(),
                        f.field.ty.as_str().to_owned(),
                        f.source_column.clone(),
                    ]
                })
                .collect();
            table::section(
                "Fields",
                &["NAME", "TYPE", "SOURCE COLUMN"],
                &rows,
                "field",
                "fields",
            )?;

            if let Some(report) = report.as_ref() {
                render_data_preview(report)?;
            }
        }

        output::status(format_args!("{DRY_RUN_FOOTER}"))
    }
}

/// Every permission has to name a resource, and every resource↔field binding
/// has to name a field, that the same file declares: `kernel::registry_config::Store::import`
/// resolves those names against the file's own `resources`/`fields` lists
/// only, never against what the database already has, so an undeclared name
/// fails the whole import. Caught here to name every offender at once, and to
/// catch them with no database at all.
fn check_resource_references(cfg: &kernel::registry_config::Config) -> crate::Result<()> {
    let declared_resources: std::collections::HashSet<&str> =
        cfg.resources.iter().map(|r| r.name.as_str()).collect();
    let declared_fields: std::collections::HashSet<&str> =
        cfg.fields.iter().map(|f| f.name.as_str()).collect();

    let orphans: Vec<String> = cfg
        .resources
        .iter()
        .flat_map(|r| {
            r.fields
                .iter()
                .filter(|b| !declared_fields.contains(b.field.as_str()))
                .map(move |b| format!("resource `{}` binds undeclared field `{}`", r.name, b.field))
        })
        .chain(
            cfg.permissions
                .iter()
                .filter(|p| !declared_resources.contains(p.resource_name.as_str()))
                .map(|p| {
                    format!(
                        "permission `{}` for role `{}` needs resource `{}`",
                        p.action.as_str(),
                        p.role,
                        p.resource_name
                    )
                }),
        )
        .collect();

    if orphans.is_empty() {
        return Ok(());
    }
    Err(crate::CliError::new(
        crate::Code::ImportUndeclaredResource,
        "the file does not declare every resource it references",
    )
    .with_detail(orphans.join("\n"))
    .with_step("Add a `[[resources]]` entry for each name above, or drop the reference."))
}

fn state(enabled: bool) -> String {
    if enabled { "enabled" } else { "disabled" }.to_owned()
}

fn render_data_preview(report: &PreviewReport) -> crate::Result<()> {
    table::key_values(&[
        ("TOTAL ROWS", report.total_rows.to_string()),
        ("UNKNOWN HEADERS", or_none(&report.unknown_headers)),
        ("MISSING REQUIRED", or_none(&report.missing_required)),
    ])?;

    let rows: Vec<Vec<String>> = report
        .type_mismatches
        .iter()
        .map(|m| {
            vec![
                m.header.clone(),
                m.expected.clone(),
                m.sample_row.to_string(),
                m.sample_value.clone(),
            ]
        })
        .collect();
    table::section(
        "Type mismatches",
        &["COLUMN", "EXPECTED", "ROW", "VALUE"],
        &rows,
        "mismatch",
        "mismatches",
    )
}

fn or_none(values: &[String]) -> String {
    if values.is_empty() {
        "(none)".to_owned()
    } else {
        values.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;

    /// Standalone parser to exercise flag defaults without the whole
    /// `charter` command tree in the way.
    #[derive(clap::Parser, Debug)]
    struct OnlyImport {
        #[command(flatten)]
        args: ImportArgs,
    }

    fn parse(argv: &[&str]) -> ImportArgs {
        OnlyImport::try_parse_from(argv).expect("parse").args
    }

    #[test]
    fn the_derive_is_well_formed() {
        <ImportArgs as clap::Args>::augment_args(clap::Command::new("import")).debug_assert();
    }

    /// Writing is opt-in: a bare `import excel` must never touch the
    /// database, so a misread spreadsheet costs nothing.
    #[test]
    fn apply_and_data_default_to_off() {
        let args = parse(&["import", "excel", "--path", "book.xlsx"]);
        let ImportCommand::Excel {
            sheet,
            resource,
            apply,
            data,
            ..
        } = args.command
        else {
            panic!("parsed the excel subcommand");
        };
        assert_eq!(sheet, None);
        assert_eq!(resource, None);
        assert!(!apply);
        assert!(!data);

        let args = parse(&["import", "csv", "--path", "people.csv"]);
        let ImportCommand::Csv { apply, data, .. } = args.command else {
            panic!("parsed the csv subcommand");
        };
        assert!(!apply);
        assert!(!data);

        let args = parse(&["import", "config", "--path", "charter.yaml"]);
        let ImportCommand::Config {
            apply, prune, yes, ..
        } = args.command
        else {
            panic!("parsed the config subcommand");
        };
        assert!(!apply, "a config import writes only under --apply too");
        assert!(!prune, "prune is off unless asked for");
        assert!(!yes);
    }

    #[test]
    fn prune_requires_apply() {
        let err =
            OnlyImport::try_parse_from(["import", "config", "--path", "charter.yaml", "--prune"])
                .expect_err("--prune needs --apply");
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::MissingRequiredArgument,
            "{err}"
        );
    }

    #[test]
    fn prune_with_apply_parses_without_yes() {
        let args = parse(&[
            "import",
            "config",
            "--path",
            "charter.yaml",
            "--apply",
            "--prune",
        ]);
        let ImportCommand::Config {
            apply, prune, yes, ..
        } = args.command
        else {
            panic!("parsed the config subcommand");
        };
        assert!(apply);
        assert!(prune);
        assert!(
            !yes,
            "confirmation is a run-time check, like resources delete"
        );
    }

    #[test]
    fn prune_yes_parses_with_apply() {
        let args = parse(&[
            "import",
            "config",
            "--path",
            "charter.yaml",
            "--apply",
            "--prune",
            "--yes",
        ]);
        let ImportCommand::Config {
            apply, prune, yes, ..
        } = args.command
        else {
            panic!("parsed the config subcommand");
        };
        assert!(apply && prune && yes);
    }

    #[test]
    fn config_long_help_says_upsert_not_a_full_sync() {
        let cmd = OnlyImport::command();
        let mut config = cmd
            .find_subcommand("config")
            .expect("config subcommand")
            .clone();
        let help = config.render_long_help().to_string();
        let lower = help.to_ascii_lowercase();

        assert!(lower.contains("upsert"), "{help}");
        assert!(
            help.contains("left alone") || lower.contains("does not delete"),
            "{help}"
        );
        assert!(
            !help.contains("this is the way to evolve an API definition"),
            "{help}"
        );
        assert!(help.contains("--prune"), "{help}");
        assert!(
            !help.contains("fully evolves") && !help.contains("fully evolve"),
            "{help}"
        );
    }

    #[test]
    fn a_config_that_declares_every_resource_and_field_it_references_passes() {
        let cfg = kernel::registry_config::from_yaml(
            "resources:\n  - name: posts\n    fields:\n      - field: title\nfields:\n  - name: \
             title\n    type: string\npermissions:\n  - resourceName: posts\n    role: public\n    \
             action: read\n",
        )
        .unwrap();
        check_resource_references(&cfg).expect("posts and title are declared");
    }

    /// `Store::import` resolves these against the file alone, so an
    /// undeclared name is a guaranteed failure — worth catching before the
    /// database is even reached.
    #[test]
    fn a_config_referencing_an_undeclared_resource_or_field_is_rejected() {
        let cfg = kernel::registry_config::from_yaml(
            "resources:\n  - name: posts\n    fields:\n      - field: bio\npermissions:\n  - \
             resourceName: tags\n    role: public\n    action: read\n",
        )
        .unwrap();
        let err = check_resource_references(&cfg).expect_err("bio and tags are undeclared");

        assert_eq!(err.code(), crate::Code::ImportUndeclaredResource);
        let detail = err.detail().expect("the orphans are listed as detail");
        assert!(
            detail.contains("resource `posts` binds undeclared field `bio`"),
            "{detail}"
        );
        assert!(
            detail.contains("permission `read` for role `public` needs resource `tags`"),
            "{detail}"
        );
    }

    #[test]
    fn renaming_a_resource_requires_naming_the_sheet() {
        let err = OnlyImport::try_parse_from([
            "import",
            "excel",
            "--path",
            "book.xlsx",
            "--resource",
            "orders",
        ])
        .expect_err("--resource alone is ambiguous across sheets");
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::MissingRequiredArgument,
            "{err}"
        );
    }

    #[test]
    fn resource_is_accepted_alongside_a_sheet() {
        let args = parse(&[
            "import",
            "excel",
            "--path",
            "book.xlsx",
            "--sheet",
            "Orders",
            "--resource",
            "orders",
            "--apply",
            "--data",
        ]);
        let ImportCommand::Excel {
            sheet,
            resource,
            apply,
            data,
            ..
        } = args.command
        else {
            panic!("parsed the excel subcommand");
        };
        assert_eq!(sheet.as_deref(), Some("Orders"));
        assert_eq!(resource.as_deref(), Some("orders"));
        assert!(apply);
        assert!(data);
    }

    #[test]
    fn or_none_labels_an_empty_list() {
        assert_eq!(or_none(&[]), "(none)");
        assert_eq!(or_none(&["a".to_owned(), "b".to_owned()]), "a, b");
    }
}
