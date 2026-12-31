//! The queue worker that `serve` keeps running beside the HTTP server.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::pin::pin;
use std::time::{Duration, Instant};

use laravel::config::Config;
use laravel::config::queue::ConnectionConfig;
use laravel::process::{Output, OutputKind, Process, RunningProcess};
use laravel::stream::StreamExt;
use laravel::task;

const FIRST_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// A worker that ran this long was healthy, so its next restart starts over at the first backoff.
const STABLE_UPTIME: Duration = Duration::from_secs(60);

/// Run `server` to completion while supervising a queue worker, then stop the worker gracefully.
pub(super) async fn alongside<T>(config: &Config, server: impl Future<Output = T>) -> T {
    let Some(worker) = Worker::configured(config) else {
        return server.await;
    };

    worker.alongside(server).await
}

struct Worker {
    command: Vec<OsString>,
    directory: PathBuf,
    grace: Duration,
}

impl Worker {
    fn configured(config: &Config) -> Option<Self> {
        let connection = &config.queue.default;
        if matches!(
            config.queue.connections.get(connection),
            None | Some(ConnectionConfig::Sync | ConnectionConfig::Discard)
        ) {
            return None;
        }

        let (exe, directory) = match std::env::current_exe().and_then(|exe| Ok((exe, std::env::current_dir()?))) {
            Ok(paths) => paths,
            Err(error) => {
                tracing::warn!(%error, "could not start the queue worker");
                return None;
            }
        };

        let mut command = vec![exe.into_os_string()];
        command.extend(["queue:work", connection, "--sleep=1", "--concurrency=4"].map(OsString::from));

        Some(Self {
            command,
            directory,
            grace: *config.server.shutdown_timeout,
        })
    }

    async fn alongside<T>(&self, server: impl Future<Output = T>) -> T {
        let mut server = pin!(server);
        let mut backoff = FIRST_BACKOFF;

        loop {
            let started = Instant::now();
            match self.start() {
                Ok(mut process) => {
                    let mut output = process.chunks();
                    let exited = async { while output.next().await.is_some() {} };

                    tokio::select! {
                        biased;
                        served = &mut server => {
                            if let Err(error) = process.stop(self.grace).await {
                                tracing::warn!(%error, "could not stop the queue worker");
                            }
                            return served;
                        }
                        () = exited => {}
                    }

                    match process.wait().await {
                        Ok(result) if result.successful() => tracing::info!("queue worker exited"),
                        Ok(result) => tracing::warn!(exit_code = result.exit_code(), "queue worker exited"),
                        Err(error) => tracing::warn!(%error, "queue worker failed"),
                    }
                }
                Err(error) => tracing::warn!(%error, "could not start the queue worker"),
            }

            if started.elapsed() >= STABLE_UPTIME {
                backoff = FIRST_BACKOFF;
            }
            tracing::info!(?backoff, "restarting the queue worker");

            tokio::select! {
                biased;
                served = &mut server => return served,
                () = task::sleep(backoff) => {}
            }
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
    }

    fn start(&self) -> laravel::Result<RunningProcess> {
        Process::new(self.command.iter().cloned())
            // The base path may be an unpacked UI directory, and the worker must find the same `.env`...
            .path(&self.directory)
            .forever()
            .quietly()
            .on_output(forward)
            .start()
    }
}

fn forward(output: &Output) {
    // INTENTIONAL: a closed output stream must not take the server down.
    let _ = match output.kind() {
        OutputKind::Stdout => {
            let mut stdout = io::stdout().lock();
            stdout.write_all(output.bytes()).and_then(|()| stdout.flush())
        }
        OutputKind::Stderr => io::stderr().lock().write_all(output.bytes()),
    };
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use laravel::Application;
    use laravel::process::{self, FakeResult, Invocation, ProcessFake};
    use tokio::sync::Notify;

    use super::*;

    fn database_queue() -> Application {
        crate::testing::configure()
            .with_env("QUEUE_CONNECTION", "database")
            .create()
    }

    fn worker(command: &[&str]) -> Worker {
        Worker {
            command: command.iter().map(OsString::from).collect(),
            directory: std::env::current_dir().unwrap(),
            grace: Duration::from_secs(5),
        }
    }

    /// Fake every process with `result` and notify once `runs` of them have started.
    fn fake_runs(runs: usize, result: fn() -> FakeResult) -> (ProcessFake, Arc<Notify>) {
        let done = Arc::new(Notify::new());
        let started = AtomicUsize::new(0);
        let notify = Arc::clone(&done);
        let processes = process::fake().with("*", move |_: &Invocation| {
            if started.fetch_add(1, Ordering::SeqCst) + 1 == runs {
                notify.notify_one();
            }
            result()
        });

        (processes, done)
    }

    #[laravel::test(app = crate::testing::create)]
    async fn the_sync_queue_starts_no_worker(app: Application) {
        let processes = process::fake();

        assert_eq!(alongside(app.config(), async { 7 }).await, 7);

        processes.assert_nothing_ran();
    }

    #[laravel::test(app = database_queue)]
    async fn the_worker_runs_the_configured_connection_and_restarts_with_backoff(app: Application) {
        let sleeps = task::fake_sleep();
        let (processes, done) = fake_runs(4, || process::result().exit_code(1));

        alongside(app.config(), done.notified()).await;

        assert_eq!(processes.ran().len(), 4);
        let cwd = std::env::current_dir().unwrap();
        processes.assert_ran_where(|process| {
            process.arguments() == ["queue:work", "database", "--sleep=1", "--concurrency=4"]
                && process.timeout().is_none()
                && process.path() == cwd
        });
        assert_eq!(sleeps.slept(), [1, 2, 4].map(Duration::from_secs));
    }

    #[laravel::test(app = crate::testing::create)]
    async fn a_worker_that_cannot_start_is_retried_up_to_the_backoff_cap(_app: Application) {
        let sleeps = task::fake_sleep();
        let (_processes, done) = fake_runs(9, || process::result().failed_to_start(io::ErrorKind::NotFound));

        worker(&["missing"]).alongside(done.notified()).await;

        assert_eq!(sleeps.slept(), [1, 2, 4, 8, 16, 32, 60, 60].map(Duration::from_secs));
    }

    #[cfg(unix)]
    #[laravel::test(app = crate::testing::create)]
    async fn stopping_the_server_terminates_the_worker_gracefully(_app: Application) {
        let directory = tempfile::tempdir().unwrap();
        let script = "trap 'touch stopped; exit 0' TERM; touch ready; while true; do sleep 0.05; done";
        let worker = Worker {
            directory: directory.path().to_path_buf(),
            ..worker(&["sh", "-c", script])
        };

        worker
            .alongside(async {
                while !directory.path().join("ready").exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;

        assert!(directory.path().join("stopped").exists());
    }
}
