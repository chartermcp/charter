use laravel::console::{Console, command};

use crate::actions::ledger;

use crate::console::error;

/// Summarize ledger activity: the busiest actions and actors, and entries per day.
#[command("ledger:summary")]
pub async fn ledger_summary(
    /// Look back this far: `30m`, `2h`, `7d`, `2w` or a date.
    #[arg(long, default_value = "7d")]
    since: String,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let summary = ledger::summary(&since).await?;

        if summary.total == 0 {
            console.info("No ledger entries in that time range.");
            return Ok(());
        }

        console.info(format!("{} ledger entries since {}.", summary.total, summary.since));

        print_counts(console, "Action", summary.actions);
        print_counts(console, "Actor", summary.actors);
        print_counts(console, "Day", summary.days);

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

fn print_counts(console: &mut Console, heading: &str, counts: Vec<(String, i64)>) {
    console.table(
        [heading, "Entries"],
        counts.into_iter().map(|(label, total)| [label, total.to_string()]),
    );
}
