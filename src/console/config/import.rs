use std::io::ErrorKind;

use laravel::console::{Console, command};

use crate::actions::config::{Import, Op, Plan};
use crate::console::error::{self, CliError, Code};

/// Import resources, fields and permissions from a TOML file. Previews the changes unless `--apply` is passed.
#[command("config:import")]
pub async fn import_config(
    /// The file to read. Defaults to `CHARTER_CONFIG_PATH`, then `charter.toml`.
    #[arg(long)]
    path: Option<String>,
    /// Write the changes. Without it nothing is written.
    #[arg(long)]
    apply: bool,
    /// Also delete resources, fields, bindings and permissions missing from the file, and drop the data tables
    /// of deleted resources. Requires `--yes` with `--apply`.
    #[arg(long)]
    prune: bool,
    /// Confirm that `--prune` may delete data.
    #[arg(long)]
    yes: bool,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        if apply && prune && !yes {
            return Err(CliError::new(
                Code::ArgsConfirmationRequired,
                "--prune deletes rows and drops their data tables. Pass --yes to confirm",
            )
            .next_step("Re-run with `--yes` once you have read what it removes.")
            .into());
        }

        let path = super::resolve_path(path, "CHARTER_CONFIG_PATH")?;
        let text = tokio::fs::read_to_string(&path).await.map_err(|error| {
            let summary = format!("could not read {}: {error}", path.display());
            let code = if error.kind() == ErrorKind::NotFound {
                Code::FileNotFound
            } else {
                Code::FileUnreadable
            };
            laravel::Error::from(CliError::new(code, summary).next_step("Check the path and permissions."))
        })?;
        let import = Import::prepare(&text, &path.display().to_string(), prune).await?;
        let plan = &import.plan;

        print_plan(plan, console);

        if !apply {
            if !plan.changes.is_empty() {
                console.info("Dry run: nothing was written. Re-run with --apply to write these changes.");
            }
            return Ok(());
        }

        if plan.changes.is_empty() {
            return Ok(());
        }

        import.apply().await?;

        console.success(format!(
            "Imported {} change{}.",
            plan.changes.len(),
            plural(plan.changes.len())
        ));

        if plan.changes.iter().any(|change| change.op == Op::Delete) {
            console.warn("If `charter serve` is running, restart it so routes match the new resources.");
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

fn print_plan(plan: &Plan, console: &mut Console) {
    if plan.changes.is_empty() {
        console.line(format!("No changes. {} already up to date.", plan.unchanged));
        return;
    }

    console.table(
        ["Type", "Name", "Change"],
        plan.changes.iter().map(|change| {
            [
                change.subject.kind().to_string(),
                change.subject.label(),
                change.op.label().to_string(),
            ]
        }),
    );
    console.line(format!("{} unchanged.", plan.unchanged));
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
