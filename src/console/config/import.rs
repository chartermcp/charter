use laravel::console::{Console, command};

use super::document::ConfigFile;
use super::sync::{self, Plan};
use super::validate;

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
    console: &mut Console,
) -> laravel::Result<()> {
    if apply && prune && !yes {
        return Err(laravel::Error::msg(
            "--prune deletes rows and drops their data tables. Pass --yes to confirm",
        ));
    }

    let path = super::resolve_path(path, "CHARTER_CONFIG_PATH")?;
    let text = tokio::fs::read_to_string(&path)
        .await
        .map_err(|error| laravel::Error::msg(format!("could not read {}: {error}", path.display())))?;
    let mut desired = ConfigFile::parse(&text)
        .map_err(|error| laravel::Error::msg(format!("could not parse {}: {error}", path.display())))?;

    let current = ConfigFile::from_database().await?;
    validate::validate(&mut desired, &current, prune).await?;

    let plan = sync::plan(&desired, &current, prune).await?;
    print_plan(&plan, console);

    if !apply {
        if !plan.changes.is_empty() {
            console.info("Dry run: nothing was written. Re-run with --apply to write these changes.");
        }
        return Ok(());
    }

    if plan.changes.is_empty() {
        return Ok(());
    }

    sync::apply(&desired, &plan).await?;

    console.success(format!(
        "Imported {} change{}.",
        plan.changes.len(),
        plural(plan.changes.len())
    ));

    if plan.changes.iter().any(|change| change.op == sync::Op::Delete) {
        console.warn("If `charter serve` is running, restart it so routes match the new resources.");
    }

    Ok(())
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
