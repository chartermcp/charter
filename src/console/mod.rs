mod assistant;
mod config;
pub(crate) mod error;
mod fields;
mod inspire;
mod ledger;
mod license;
mod mcp;
mod new;
mod permissions;
mod picker;
mod resources;
mod roles;
mod serve;
mod tokens;
mod users;
mod version;
mod webhooks;

use laravel::console::Console;
use laravel::schedule::{self, Schedule};

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("inspire").hourly();
}

/// Tell the user a list is empty and ask whether to create the first entry.
///
/// Declines by default so non-interactive runs never start a create flow.
async fn offer_to_create(console: &mut Console, singular: &str, plural: &str) -> laravel::Result<bool> {
    console.info(format!("No {plural} found."));
    Ok(console
        .confirm(format!("Create a new {singular}?"))
        .default(false)
        .await?)
}
