//! Daily cleanup of finished webhook deliveries, dead access tokens, and failed queue jobs.

use std::time::Duration;

use laravel::cache;
use laravel::config::queue::FailedJobs;
use laravel::db::{self, Builder, col};
use laravel::prelude::*;
use laravel::time::Timestamp;

use crate::config::charter::Charter;

const LOCK: &str = "charter:pruning";
const RECENT: &str = "charter:pruning:recent";
const BATCH_SIZE: u64 = 1_000;
const SECONDS_PER_DAY: u64 = 86_400;

/// How many rows one run deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pruned {
    pub deliveries: u64,
    pub tokens: u64,
    pub failed_jobs: u64,
}

/// Prune at most once a day across every server and scheduler that share a cache store.
pub async fn run_daily() -> laravel::Result<()> {
    if retention_days() == 0 {
        return Ok(());
    }

    cache::lock(LOCK, 30.minutes())?
        .get(async || {
            if cache::has(RECENT).await? {
                return Ok(());
            }

            let pruned = prune().await?;
            // Shorter than a day so the next daily run is never turned away by clock drift...
            cache::put(RECENT, true, 23.hours()).await?;

            tracing::info!(
                deliveries = pruned.deliveries,
                tokens = pruned.tokens,
                failed_jobs = pruned.failed_jobs,
                "pruned expired records"
            );
            Ok(())
        })
        .await?;

    Ok(())
}

/// Delete finished webhook deliveries, expired or revoked tokens, and failed jobs older than
/// `CHARTER_PRUNE_AFTER_DAYS`.
pub async fn prune() -> laravel::Result<Pruned> {
    let days = retention_days();
    if days == 0 {
        return Ok(Pruned::default());
    }

    let age = Duration::from_secs(u64::from(days) * SECONDS_PER_DAY);
    let cutoff = laravel::now().timestamp().checked_sub(age).unwrap_or(Timestamp::MIN);

    let deliveries = db::table("_webhook_deliveries")
        .filter(col("status").is_in(["succeeded", "failed"]) & col("updated_at").lt(cutoff));
    let tokens = db::table("_tokens").filter(col("expires_at").lt(cutoff) | col("revoked_at").lt(cutoff));

    Ok(Pruned {
        deliveries: delete_in_batches(deliveries).await?,
        tokens: delete_in_batches(tokens).await?,
        failed_jobs: prune_failed_jobs(cutoff).await?,
    })
}

fn retention_days() -> u32 {
    laravel::config().section::<Charter>().prune_after_days
}

/// The same rows `queue:flush --hours` deletes, which the framework only exposes as a command.
async fn prune_failed_jobs(cutoff: Timestamp) -> laravel::Result<u64> {
    let FailedJobs::Database(failed) = laravel::config().queue.failed.clone() else {
        return Ok(0);
    };

    let connection = match &failed.connection {
        Some(name) => db::connection(name)?,
        None => db::default_connection()?,
    };

    delete_in_batches(
        connection
            .table(failed.table.as_str())
            .filter(col("failed_at").lt(cutoff)),
    )
    .await
}

async fn delete_in_batches(rows: Builder) -> laravel::Result<u64> {
    let batch = rows.clone().select(["id"]).limit(BATCH_SIZE);
    let delete = rows.filter(col("id").is_in(batch));

    let mut total = 0;
    loop {
        let deleted = delete.delete().await?;
        total += deleted;
        if deleted < BATCH_SIZE {
            return Ok(total);
        }
    }
}
