use laravel::console::{Console, command};

use super::list::print_entries;
use crate::actions::ledger;

use crate::console::error;

/// Show everything that ever happened to one record, oldest first.
#[command("ledger:history")]
pub async fn ledger_history(
    /// The record, as `role:editor`, `user:ada@example.com` or an id.
    #[arg(required = false)]
    object: Option<String>,
    /// How many of the latest entries to show.
    #[arg(long, default_value_t = 100)]
    limit: u64,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let raw = match object {
            Some(object) => object,
            None => {
                console
                    .ask("Which record? (e.g. role:editor, user:ada@example.com, or an id)")
                    .required(true)
                    .await?
            }
        };

        let record = ledger::resolve_record(&raw).await?;
        let entries = ledger::history(&record, limit).await?;

        console.info(format!(
            "{} ledger entries involving {}:{}.",
            entries.len(),
            record.kind,
            record.label
        ));
        print_entries(console, &entries);

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
