mod assistant;
mod config;
pub(crate) mod error;
mod fields;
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
mod worker;

use laravel::console::Console;
use laravel::foundation::Host;
use laravel::schedule::{self, Schedule};
use laravel::task::Ticks;
use laravel::time::ToSpan;

use crate::actions::pruning;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.call(pruning::run_daily).name("prune").daily();
}

/// Prune from `serve` too, so deployments without a scheduler still clean up.
pub(crate) fn ticks(ticks: &mut Ticks) {
    ticks
        .every(1.hour(), pruning::run_daily)
        .name("prune")
        .immediately()
        .jitter(5.minutes())
        .when(is_serving);
}

/// `serve` enables ticks itself, so both its HTTP and TLS paths report `Host::Command("serve")`.
fn is_serving(host: &Host) -> bool {
    match host {
        Host::Server => true,
        Host::Command(name) => name == "serve",
        Host::Worker { .. } => false,
    }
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
