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
/// Run this as its own process alongside `charter serve --no-worker` when job
/// throughput should scale independently of HTTP throughput; several workers
/// can share the same queues without ever processing a job twice. `charter
/// serve` (worker on by default) and `charter dev` run the same worker
/// in-process instead, which is enough for a single-process deployment.
///
/// Applies the database schema first, the same way `charter serve` does (safe to
/// re-run). The database comes from DATABASE_URL when set; otherwise
/// sqlite:./charter.db.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct WorkArgs {
    /// Queue to consume; repeat to add more [default: every queue a
    /// first-party job uses]
    // `value_delimiter` makes the env fallback usable: a variable can't
    // repeat a flag, so it has to arrive as one comma-separated value.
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
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        let database_url = crate::settings::database_url()?;

        // Multi-thread, unlike the one-shot `migrate`/`import`: this process
        // runs `--concurrency` jobs at once, across more than one core.
        let rt = tokio::runtime::Builder::new_multi_thread()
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

            // The shared allow-list unless `--queue` narrowed it.
            let queues = if self.queues.is_empty() {
                server::jobs::QUEUES.join(", ")
            } else {
                self.queues.join(", ")
            };
            crate::output::status(format_args!(
                "Worker started — queues: {queues}, concurrency: {}",
                self.concurrency
            ))?;

            // An empty `--queue` list is a documented builder no-op.
            let mut worker = server::jobs::worker(pool, ctx.telemetry())
                .queues(self.queues.clone())
                .concurrency(self.concurrency);

            if let Some(secs) = self.visibility_timeout {
                worker = worker.visibility_timeout(Duration::from_secs(secs));
            }

            // Ctrl-C stops claiming; in-flight jobs drain before `run`
            // returns. No shutdown call here: `crate::run` owns the one
            // shutdown, made after this returns, so nothing is lost to an
            // early flush.
            worker
                .run(async {
                    drop(tokio::signal::ctrl_c().await);
                })
                .await
                .map_err(|e| {
                    crate::CliError::new(crate::Code::DbQueryFailed, "the queue worker failed")
                        .with_detail(e.to_string())
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Catches a malformed derive under `cargo test` rather than at first run.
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
        /// Parse an argv, with the real env fallbacks left in play.
        fn try_parse_from_args<'a>(argv: impl IntoIterator<Item = &'a str>) -> Self {
            let matches = <Self as clap::Args>::augment_args(clap::Command::new("work"))
                .get_matches_from(argv);
            <Self as clap::FromArgMatches>::from_arg_matches(&matches).unwrap()
        }
    }
}
