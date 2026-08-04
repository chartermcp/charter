use std::time::Duration;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter work
  charter work --queue webhooks --concurrency 8
  charter work --queue imports --visibility-timeout 900";

/// Run a background job worker
///
/// Claims jobs from the queues below and runs them, until interrupted. Every
/// first-party job type is registered, so one worker with no flags handles
/// everything the API dispatches: webhook deliveries and CSV import batches.
///
/// Run this as its own process alongside `charter serve` when job throughput
/// should scale independently of HTTP throughput; several workers can share the
/// same queues without ever processing a job twice. `charter serve --worker` and
/// `charter dev` run the same worker in-process instead, which is enough for a
/// single-process deployment.
///
/// Applies the database schema first, the same way `charter serve` does (safe to
/// re-run). The database comes from DATABASE_URL, read from the environment or
/// ./.env.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct WorkArgs {
    /// Queue to consume; repeat to add more [default: every queue a
    /// first-party job uses]
    // `value_delimiter` is what makes the environment fallback usable: a
    // variable can't repeat a flag, so `CHARTER_WORK_QUEUES=imports,webhooks`
    // has to arrive as one comma-separated value.
    #[arg(
        long = "queue",
        value_name = "NAME",
        env = "CHARTER_WORK_QUEUES",
        value_delimiter = ','
    )]
    queues: Vec<String>,

    /// Max jobs to run at once
    #[arg(
        long,
        short,
        value_name = "N",
        env = "CHARTER_WORK_CONCURRENCY",
        default_value_t = server::DEFAULT_WORKER_CONCURRENCY
    )]
    concurrency: usize,

    /// Seconds before a claimed job is considered crashed and offered to
    /// another worker [default: 300]
    ///
    /// Must exceed the longest a job can legitimately run, or a slow job gets
    /// picked up a second time while the first attempt is still going.
    #[arg(long, value_name = "SECS", env = "CHARTER_WORK_VISIBILITY_TIMEOUT")]
    visibility_timeout: Option<u64>,
}

impl WorkArgs {
    // sync entrypoint: dispatch stays uniform across subcommands
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> std::io::Result<()> {
        let database_url = crate::settings::database_url()?;

        // Multi-thread, unlike the one-shot `migrate`/`import`: this process
        // exists to run `--concurrency` jobs at once, and they should land on
        // more than one core.
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;

            db::ensure_schema(&pool, &[ledger::STATEMENTS])
                .await
                .map_err(std::io::Error::other)?;

            // Report the queues actually being consumed, which is the shared
            // allow-list unless `--queue` narrowed it — the first thing to
            // check when a dispatched job appears to be ignored.
            let queues = if self.queues.is_empty() {
                server::jobs::QUEUES.join(", ")
            } else {
                self.queues.join(", ")
            };
            crate::output::status(format_args!(
                "Worker started — queues: {queues}, concurrency: {}",
                self.concurrency
            ))?;

            // An empty `--queue` list is a documented no-op on the builder, so
            // the allow-list's own queues survive.
            let mut worker = server::jobs::worker(pool, ctx.telemetry())
                .queues(self.queues.clone())
                .concurrency(self.concurrency);

            if let Some(secs) = self.visibility_timeout {
                worker = worker.visibility_timeout(Duration::from_secs(secs));
            }

            // Ctrl-C stops claiming; in-flight jobs are drained before `run`
            // returns, so a job is never abandoned mid-attempt on a clean exit.
            // No `ctx.telemetry().shutdown()` here on purpose: `crate::run`
            // owns the one shutdown call, made after this function returns —
            // i.e. after ctrl-c has already drained every in-flight job — so
            // nothing exported here is lost to a flush that ran too early.
            worker
                .run(async {
                    drop(tokio::signal::ctrl_c().await);
                })
                .await
                .map_err(std::io::Error::other)
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    /// A `value_parser` whose output type disagrees with its action is a
    /// debug-assert failure, so this catches a malformed derive under
    /// `cargo test` rather than at first run.
    #[test]
    fn the_derive_is_well_formed() {
        <WorkArgs as clap::Args>::augment_args(clap::Command::new("work")).debug_assert();
    }

    #[test]
    fn queues_accumulate_across_repeated_flags() {
        let args =
            WorkArgs::try_parse_from_args(["work", "--queue", "imports", "--queue", "webhooks"]);

        assert_eq!(args.queues, ["imports", "webhooks"]);
    }

    #[test]
    fn a_comma_separated_value_is_split() {
        let args = WorkArgs::try_parse_from_args(["work", "--queue", "imports,webhooks"]);

        assert_eq!(args.queues, ["imports", "webhooks"]);
    }

    #[test]
    fn no_queue_flag_leaves_the_list_empty_for_the_allow_list_to_fill() {
        let args = WorkArgs::try_parse_from_args(["work"]);

        assert!(args.queues.is_empty());
        assert_eq!(args.concurrency, server::DEFAULT_WORKER_CONCURRENCY);
        assert_eq!(args.visibility_timeout, None);
    }

    impl WorkArgs {
        /// Parse an argv, with the environment fallbacks the real parse would
        /// consult deliberately left in play — no test here sets them.
        fn try_parse_from_args<'a>(argv: impl IntoIterator<Item = &'a str>) -> Self {
            let matches = <Self as clap::Args>::augment_args(clap::Command::new("work"))
                .get_matches_from(argv);
            <Self as clap::FromArgMatches>::from_arg_matches(&matches).unwrap()
        }
    }
}
