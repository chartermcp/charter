use laravel::console::{Console, command};
use laravel::db::{self, AssertSqlSafe, col};
use laravel::time::Timestamp;

use super::parse_when;
use crate::models::LedgerEntry;

const ACTOR: &str = "coalesce(subject->>'email', 'system')";
const DAY: &str = "to_char(occurred_at, 'YYYY-MM-DD')";

/// Summarize ledger activity: the busiest actions and actors, and entries per day.
#[command("ledger:summary")]
pub async fn ledger_summary(
    /// Look back this far: `30m`, `2h`, `7d`, `2w` or a date.
    #[arg(long, default_value = "7d")]
    since: String,
    console: &mut Console,
) -> laravel::Result<()> {
    let since = parse_when(&since, false)?;

    let total = LedgerEntry::query()
        .filter(LedgerEntry::occurred_at.ge(since))
        .count()
        .await?;

    if total == 0 {
        console.info("No ledger entries in that time range.");
        return Ok(());
    }

    console.info(format!("{total} ledger entries since {since}."));

    print_counts(console, "Action", counts(r"action", since, false, 10).await?);
    print_counts(console, "Actor", counts(ACTOR, since, false, 10).await?);
    print_counts(console, "Day", counts(DAY, since, true, 31).await?);

    Ok(())
}

async fn counts(
    expression: &'static str,
    since: Timestamp,
    by_label: bool,
    limit: u64,
) -> laravel::Result<Vec<(String, i64)>> {
    let query = db::table("_ledger_entries")
        .filter(col("occurred_at").ge(since))
        .select((
            db::raw!(AssertSqlSafe(expression)).alias("label"),
            col("*").count().alias("total"),
        ))
        .group_by([db::raw!(AssertSqlSafe(expression))]);

    let query = if by_label {
        query.order_by(db::raw!(AssertSqlSafe(expression)))
    } else {
        query.order_by(db::raw!("count(*)").desc())
    };

    query.limit(limit).get::<(String, i64)>().await
}

fn print_counts(console: &mut Console, heading: &str, counts: Vec<(String, i64)>) {
    console.table(
        [heading, "Entries"],
        counts.into_iter().map(|(label, total)| [label, total.to_string()]),
    );
}
