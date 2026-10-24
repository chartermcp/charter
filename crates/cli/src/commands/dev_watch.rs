//! Keep a registry file and the database in step while `charter dev` runs.
//!
//! Database edits (CLI, HTTP, MCP) are noticed by re-exporting the registry.
//! File edits are noticed by a directory watcher filtered to the config path
//! (so sibling SQLite WAL traffic does not reset debounce), with the same
//! export poll as a backstop. The loop remembers the last text it wrote so
//! its own save does not apply again.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kernel::registry_config::Config;
use notify::Watcher;

const POLL: Duration = Duration::from_millis(500);
const DEBOUNCE: Duration = Duration::from_millis(300);

/// What to do with the file and the database when `charter dev` starts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StartupAction {
    /// No file yet: write the database out.
    WriteFromDatabase,
    /// File present and the registry is empty: apply the file.
    ApplyFile,
    /// Both sides already match.
    Idle,
    /// Both sides differ, or the file does not parse. Change neither.
    Hold,
}

/// Decide the startup sync from facts the caller already gathered.
#[expect(clippy::fn_params_excessive_bools)]
#[must_use]
pub(crate) const fn startup_action(
    file_present: bool,
    file_parses: bool,
    db_empty: bool,
    equivalent: bool,
) -> StartupAction {
    if !file_present {
        StartupAction::WriteFromDatabase
    } else if !file_parses {
        StartupAction::Hold
    } else if db_empty {
        StartupAction::ApplyFile
    } else if equivalent {
        StartupAction::Idle
    } else {
        StartupAction::Hold
    }
}

/// What one watch tick should do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TickAction {
    /// Nothing to apply or write.
    None,
    /// The file changed and parsed: make the database match it.
    Reconcile,
    /// The database changed, or the file disappeared: rewrite the file.
    WriteFile,
}

/// Inputs to [`tick_action`]. Borrowed so tests can pass string literals.
pub(crate) struct TickInput<'a> {
    pub file_changed: bool,
    pub file_text: Option<&'a str>,
    pub file_parses: bool,
    pub db_text: &'a str,
    pub last_written: &'a str,
    pub last_seen_file: &'a str,
}

/// A file change wins over a database change in the same tick. Text this
/// process just wrote is ignored.
#[must_use]
pub(crate) fn tick_action(input: &TickInput<'_>) -> TickAction {
    if input.file_changed {
        match input.file_text {
            None => return TickAction::WriteFile,
            Some(text) if text == input.last_written || text == input.last_seen_file => {}
            Some(_) if !input.file_parses => return TickAction::None,
            Some(_) => return TickAction::Reconcile,
        }
    }
    if input.db_text == input.last_written {
        TickAction::None
    } else {
        TickAction::WriteFile
    }
}

struct Baseline {
    last_written: String,
    last_seen_file: String,
}

/// Stops the watch thread when dropped, which is after `Server::run` returns.
pub(crate) struct WatchGuard {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for WatchGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

/// Apply the startup policy, then mirror the file and the database until dropped.
///
/// # Errors
///
/// Startup fails when the database cannot be read, the file cannot be written,
/// or an empty registry was supposed to load a file that does not apply.
pub(crate) fn start(
    path: PathBuf,
    database_url: String,
    telemetry: otel::Handle,
) -> crate::Result<WatchGuard> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let baseline = rt.block_on(prepare(&path, &database_url, &telemetry))?;

    let (tx, rx) = mpsc::channel();
    let config_path = path.clone();
    let mut watcher =
        notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
            if let Ok(event) = res
                && event_affects_config(&event, &config_path)
            {
                let _ = tx.send(());
            }
        })
        .map_err(watch_setup)?;
    watcher
        .watch(watch_dir(&path), notify::RecursiveMode::NonRecursive)
        .map_err(watch_setup)?;

    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name("charter-dev-watch".to_owned())
        .spawn(move || {
            let _watcher = watcher;
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    tracing::error!(error = %err, "config watch could not start its runtime");
                    return;
                }
            };
            rt.block_on(run_loop(
                path,
                database_url,
                telemetry,
                baseline,
                rx,
                stop_thread,
            ));
        })
        .map_err(|err| {
            crate::CliError::new(crate::Code::RuntimeInternal, "could not start config watch")
                .with_detail(err.to_string())
                .with_step("Pass --no-watch to start without mirroring the file.")
        })?;

    Ok(WatchGuard {
        stop,
        thread: Some(thread),
    })
}

async fn prepare(
    path: &Path,
    database_url: &str,
    telemetry: &otel::Handle,
) -> crate::Result<Baseline> {
    let store = connect_store(database_url, telemetry).await?;
    let db_cfg = store.export().await.map_err(|err| export_failed(&err))?;
    let db_text = serialize(path, &db_cfg).map_err(|err| serialize_failed(&err))?;
    let file_text = read_to_string(path)?;
    let parsed = file_text.as_deref().map(|text| parse_config(path, text));
    let file_parses = matches!(parsed, Some(Ok(_)));
    let equivalent = match &parsed {
        Some(Ok(cfg)) => kernel::registry_config::configs_equivalent(cfg, &db_cfg),
        Some(Err(_)) | None => false,
    };
    let action = startup_action(
        file_text.is_some(),
        file_parses,
        db_cfg.is_empty(),
        equivalent,
    );
    match action {
        StartupAction::WriteFromDatabase => {
            atomic_write(path, &db_text)?;
            Ok(Baseline {
                last_written: db_text.clone(),
                last_seen_file: db_text,
            })
        }
        StartupAction::ApplyFile => apply_on_start(path, &store, parsed, file_text).await,
        StartupAction::Idle | StartupAction::Hold => {
            if action == StartupAction::Hold {
                report_hold(path, parsed.as_ref(), &db_cfg);
            }
            Ok(Baseline {
                last_written: db_text,
                last_seen_file: file_text.unwrap_or_default(),
            })
        }
    }
}

async fn apply_on_start(
    path: &Path,
    store: &kernel::registry_config::Store,
    parsed: Option<kernel::registry_config::Result<Config>>,
    file_text: Option<String>,
) -> crate::Result<Baseline> {
    let cfg = match parsed {
        Some(Ok(cfg)) => cfg,
        Some(Err(err)) => return Err(parse_failed(path, &err)),
        None => {
            return Err(crate::CliError::new(
                crate::Code::FileNotFound,
                format!(
                    "config file {} disappeared before it could be applied",
                    path.display()
                ),
            ));
        }
    };
    store
        .reconcile(&cfg)
        .await
        .map_err(|err| reconcile_failed(path, &err))?;
    let exported = store.export().await.map_err(|err| export_failed(&err))?;
    let canonical = serialize(path, &exported).map_err(|err| serialize_failed(&err))?;
    if file_text.as_deref() != Some(canonical.as_str()) {
        atomic_write(path, &canonical)?;
    }
    Ok(Baseline {
        last_written: canonical.clone(),
        last_seen_file: canonical,
    })
}

fn report_hold(
    path: &Path,
    parsed: Option<&kernel::registry_config::Result<Config>>,
    db_cfg: &Config,
) {
    match parsed {
        Some(Ok(cfg)) => {
            let totals = kernel::registry_config::diff(cfg, db_cfg).totals();
            tracing::warn!(
                path = %path.display(),
                created = totals.created,
                updated = totals.updated,
                would_remain = totals.would_remain,
                "config file and the database differ; neither side was changed. Save the file to apply it, or change the database to rewrite the file"
            );
        }
        Some(Err(err)) => {
            tracing::warn!(
                path = %path.display(),
                error = %err,
                "config file could not be parsed; neither side was changed"
            );
        }
        None => {}
    }
}

async fn run_loop(
    path: PathBuf,
    database_url: String,
    telemetry: otel::Handle,
    mut state: Baseline,
    rx: Receiver<()>,
    stop: Arc<AtomicBool>,
) {
    let store = match connect_store(&database_url, &telemetry).await {
        Ok(store) => store,
        Err(err) => {
            tracing::error!(error = %err, "config watch could not connect");
            return;
        }
    };
    let mut pending_since: Option<Instant> = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let timeout = pending_since.map_or(POLL, |start| DEBOUNCE.saturating_sub(start.elapsed()));
        let notified = wait_notify(&rx, timeout);
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Err(err) = tick_once(&store, &path, &mut state, &mut pending_since, notified).await {
            tracing::warn!(error = %err, path = %path.display(), "config watch skipped a change");
        }
    }
}

async fn tick_once(
    store: &kernel::registry_config::Store,
    path: &Path,
    state: &mut Baseline,
    pending_since: &mut Option<Instant>,
    notified: bool,
) -> crate::Result<()> {
    let file_text = read_to_string(path)?;
    if file_is_dirty(file_text.as_deref(), state) {
        if notified || pending_since.is_none() {
            *pending_since = Some(Instant::now());
        }
        let ready = pending_since.is_some_and(|start| start.elapsed() >= DEBOUNCE);
        if !ready {
            return Ok(());
        }
        *pending_since = None;
        return on_file_change(store, path, state, file_text).await;
    }
    *pending_since = None;
    if let Some(text) = file_text.as_deref()
        && text == state.last_written
    {
        state.last_seen_file.clone_from(&state.last_written);
    }
    on_db_poll(store, path, state).await
}

fn file_is_dirty(text: Option<&str>, state: &Baseline) -> bool {
    text.map_or(
        !state.last_written.is_empty() || !state.last_seen_file.is_empty(),
        |text| text != state.last_seen_file && text != state.last_written,
    )
}

async fn on_file_change(
    store: &kernel::registry_config::Store,
    path: &Path,
    state: &mut Baseline,
    file_text: Option<String>,
) -> crate::Result<()> {
    let parses = file_text
        .as_deref()
        .is_some_and(|text| parse_config(path, text).is_ok());
    let db_text = export_text(store, path).await?;
    let action = tick_action(&TickInput {
        file_changed: true,
        file_text: file_text.as_deref(),
        file_parses: parses,
        db_text: &db_text,
        last_written: &state.last_written,
        last_seen_file: &state.last_seen_file,
    });
    match action {
        TickAction::None => {
            if let Some(text) = file_text
                && !parses
                && text != state.last_seen_file
            {
                tracing::warn!(
                    path = %path.display(),
                    "config file did not parse; the database was left unchanged"
                );
                state.last_seen_file = text;
            }
            Ok(())
        }
        TickAction::Reconcile => reconcile_file(store, path, state, file_text).await,
        TickAction::WriteFile => {
            write_snapshot(path, state, db_text)?;
            Ok(())
        }
    }
}

async fn reconcile_file(
    store: &kernel::registry_config::Store,
    path: &Path,
    state: &mut Baseline,
    file_text: Option<String>,
) -> crate::Result<()> {
    let Some(text) = file_text else {
        return Ok(());
    };
    let cfg = match parse_config(path, &text) {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "config file did not parse; the database was left unchanged");
            state.last_seen_file = text;
            return Ok(());
        }
    };
    if let Err(err) = store.reconcile(&cfg).await {
        tracing::warn!(
            path = %path.display(),
            error = %err,
            "config file was not applied; the database was left unchanged"
        );
        state.last_seen_file = text;
        return Ok(());
    }
    let canonical = export_text(store, path).await?;
    if canonical != text {
        atomic_write(path, &canonical)?;
    }
    state.last_written.clone_from(&canonical);
    state.last_seen_file = canonical;
    Ok(())
}

async fn on_db_poll(
    store: &kernel::registry_config::Store,
    path: &Path,
    state: &mut Baseline,
) -> crate::Result<()> {
    let db_text = export_text(store, path).await?;
    let action = tick_action(&TickInput {
        file_changed: false,
        file_text: None,
        file_parses: true,
        db_text: &db_text,
        last_written: &state.last_written,
        last_seen_file: &state.last_seen_file,
    });
    if action == TickAction::WriteFile {
        write_snapshot(path, state, db_text)?;
    }
    Ok(())
}

fn write_snapshot(path: &Path, state: &mut Baseline, db_text: String) -> crate::Result<()> {
    atomic_write(path, &db_text)?;
    state.last_written.clone_from(&db_text);
    state.last_seen_file = db_text;
    Ok(())
}

async fn export_text(store: &kernel::registry_config::Store, path: &Path) -> crate::Result<String> {
    let cfg = store.export().await.map_err(|err| export_failed(&err))?;
    serialize(path, &cfg).map_err(|err| serialize_failed(&err))
}

async fn connect_store(
    database_url: &str,
    telemetry: &otel::Handle,
) -> crate::Result<kernel::registry_config::Store> {
    let options = kernel::db::ConnectOptions::new(database_url);
    let pool = kernel::db::connect(&options)
        .await
        .map_err(|err| crate::settings::connect_failed(&options.url, err))?;
    kernel::db::migrate(&pool)
        .await
        .map_err(crate::CliError::from)?;
    Ok(kernel::registry_config::Store::new(pool).with_telemetry(Arc::clone(telemetry)))
}

fn wait_notify(rx: &Receiver<()>, timeout: Duration) -> bool {
    match rx.recv_timeout(timeout) {
        Ok(()) => {
            while rx.try_recv().is_ok() {}
            true
        }
        Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => false,
    }
}

fn watch_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        Some(_) | None => Path::new("."),
    }
}

/// Whether a directory-watch event is about the config file, not a sibling
/// like `charter.db-wal`. Rescan flags are treated as a hit so missed events
/// still wake the loop.
fn event_affects_config(event: &notify::Event, config: &Path) -> bool {
    if event.need_rescan() {
        return true;
    }
    let Some(name) = config.file_name() else {
        return false;
    };
    event.paths.iter().any(|p| p.file_name() == Some(name))
}

fn is_yaml(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml"))
}

fn parse_config(path: &Path, text: &str) -> kernel::registry_config::Result<Config> {
    if is_yaml(path) {
        return Err(kernel::registry_config::Error::YamlUnsupported {
            path: path.display().to_string(),
        });
    }
    kernel::registry_config::from_toml(text)
}

fn serialize(path: &Path, cfg: &Config) -> kernel::registry_config::Result<String> {
    if is_yaml(path) {
        return Err(kernel::registry_config::Error::YamlUnsupported {
            path: path.display().to_string(),
        });
    }
    kernel::registry_config::to_toml(cfg)
}

fn read_to_string(path: &Path) -> crate::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(crate::CliError::new(
            crate::Code::FileUnreadable,
            format!("could not read {}", path.display()),
        )
        .with_detail(err.to_string())),
    }
}

fn atomic_write(path: &Path, contents: &str) -> crate::Result<()> {
    let tmp = temp_path(path);
    let write = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(err) = write {
        drop(std::fs::remove_file(&tmp));
        return Err(crate::CliError::new(
            crate::Code::FileUnwritable,
            format!("could not write {}", path.display()),
        )
        .with_detail(err.to_string()));
    }
    Ok(())
}

fn temp_path(path: &Path) -> PathBuf {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    PathBuf::from(tmp)
}

fn watch_setup(err: impl std::fmt::Display) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RuntimeInternal,
        "could not watch the config file",
    )
    .with_detail(err.to_string())
    .with_step("Pass --no-watch to start without mirroring the file.")
}

fn export_failed(err: &kernel::registry_config::Error) -> crate::CliError {
    crate::CliError::new(
        crate::Code::DbQueryFailed,
        "could not read the current configuration",
    )
    .with_detail(err.to_string())
}

fn serialize_failed(err: &kernel::registry_config::Error) -> crate::CliError {
    crate::CliError::new(
        crate::Code::RuntimeSerializationFailed,
        "could not serialize the configuration",
    )
    .with_detail(err.to_string())
}

fn parse_failed(path: &Path, err: &kernel::registry_config::Error) -> crate::CliError {
    crate::CliError::new(
        crate::Code::ConfigInvalidFile,
        format!("could not load the config at {}", path.display()),
    )
    .with_detail(err.to_string())
}

fn reconcile_failed(path: &Path, err: &kernel::registry_config::Error) -> crate::CliError {
    let (code, summary) = match err {
        kernel::registry_config::Error::UndeclaredReferences(_) => (
            crate::Code::ImportUndeclaredResource,
            "the file does not declare every resource it references",
        ),
        kernel::registry_config::Error::FieldStillBound { .. } => (
            crate::Code::RegistryBound,
            "a field in the database is still bound",
        ),
        kernel::registry_config::Error::Io(_)
        | kernel::registry_config::Error::YamlUnsupported { .. }
        | kernel::registry_config::Error::Toml(_)
        | kernel::registry_config::Error::TomlSerialize(_)
        | kernel::registry_config::Error::Validation { .. }
        | kernel::registry_config::Error::WebhookRetryConfig { .. }
        | kernel::registry_config::Error::UnknownResource(_)
        | kernel::registry_config::Error::UnknownField(_) => (
            crate::Code::ConfigInvalidFile,
            "could not apply the configuration",
        ),
        kernel::registry_config::Error::Json(_)
        | kernel::registry_config::Error::UnknownFieldType(_)
        | kernel::registry_config::Error::UnknownAction(_)
        | kernel::registry_config::Error::DanglingForeignKey { .. }
        | kernel::registry_config::Error::Db(_)
        | kernel::registry_config::Error::Sqlx(_) => (
            crate::Code::DbQueryFailed,
            "could not apply the configuration",
        ),
    };
    crate::CliError::new(code, format!("{summary} ({})", path.display()))
        .with_detail(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_holds_when_both_sides_differ() {
        assert_eq!(
            startup_action(true, true, false, false),
            StartupAction::Hold
        );
    }

    #[test]
    fn startup_writes_a_missing_file_and_applies_an_empty_database() {
        assert_eq!(
            startup_action(false, false, true, false),
            StartupAction::WriteFromDatabase
        );
        assert_eq!(
            startup_action(true, true, true, false),
            StartupAction::ApplyFile
        );
        assert_eq!(startup_action(true, true, false, true), StartupAction::Idle);
        assert_eq!(
            startup_action(true, false, false, false),
            StartupAction::Hold
        );
    }

    #[test]
    fn an_own_write_is_ignored() {
        let text = "[[resources]]\nname = \"posts\"\n";
        assert_eq!(
            tick_action(&TickInput {
                file_changed: true,
                file_text: Some(text),
                file_parses: true,
                db_text: text,
                last_written: text,
                last_seen_file: "",
            }),
            TickAction::None
        );
    }

    #[test]
    fn a_database_change_schedules_a_file_write() {
        assert_eq!(
            tick_action(&TickInput {
                file_changed: false,
                file_text: Some(""),
                file_parses: true,
                db_text: "[[resources]]\nname = \"posts\"\n",
                last_written: "",
                last_seen_file: "",
            }),
            TickAction::WriteFile
        );
    }

    #[test]
    fn a_file_change_schedules_reconcile() {
        assert_eq!(
            tick_action(&TickInput {
                file_changed: true,
                file_text: Some("[[fields]]\nname = \"title\"\ntype = \"string\"\n"),
                file_parses: true,
                db_text: "",
                last_written: "",
                last_seen_file: "",
            }),
            TickAction::Reconcile
        );
    }

    #[test]
    fn an_invalid_file_schedules_nothing() {
        assert_eq!(
            tick_action(&TickInput {
                file_changed: true,
                file_text: Some("not toml {"),
                file_parses: false,
                db_text: "",
                last_written: "",
                last_seen_file: "",
            }),
            TickAction::None
        );
    }

    #[test]
    fn watcher_ignores_sibling_sqlite_files() {
        let config = Path::new("/tmp/project/charter.toml");
        let wal = notify::Event::new(notify::EventKind::Any)
            .add_path(PathBuf::from("/tmp/project/charter.db-wal"));
        let shm = notify::Event::new(notify::EventKind::Any)
            .add_path(PathBuf::from("/tmp/project/charter.db-shm"));
        let db = notify::Event::new(notify::EventKind::Any)
            .add_path(PathBuf::from("/tmp/project/charter.db"));
        assert!(!event_affects_config(&wal, config));
        assert!(!event_affects_config(&shm, config));
        assert!(!event_affects_config(&db, config));
    }

    #[test]
    fn watcher_notices_the_config_file() {
        let config = Path::new("/tmp/project/charter.toml");
        let event = notify::Event::new(notify::EventKind::Any)
            .add_path(PathBuf::from("/tmp/project/charter.toml"));
        assert!(event_affects_config(&event, config));
    }

    #[test]
    fn watcher_treats_a_rescan_as_a_config_hit() {
        let config = Path::new("/tmp/project/charter.toml");
        let event =
            notify::Event::new(notify::EventKind::Any).set_flag(notify::event::Flag::Rescan);
        assert!(event_affects_config(&event, config));
    }

    #[tokio::test]
    async fn a_resource_created_in_the_registry_is_a_file_write() {
        let options = kernel::db::ConnectOptions::new("sqlite::memory:").with_max_connections(1);
        let pool = kernel::db::connect(&options).await.expect("sqlite");
        kernel::db::migrate(&pool).await.expect("migrate");
        let db = kernel::db::database_for_pool(&pool, otel::noop());
        kernel::registry::Resources::new(db)
            .create(kernel::types::CreateResourceInput {
                name: "posts".to_owned(),
                description: None,
                enabled: Some(true),
                read_only: None,
                allow_anonymous_access: None,
            })
            .await
            .expect("create resource");

        let store = kernel::registry_config::Store::new(pool);
        let cfg = store.export().await.expect("export");
        let db_text = kernel::registry_config::to_toml(&cfg).expect("toml");
        assert!(db_text.contains("posts"), "{db_text}");
        assert_eq!(
            tick_action(&TickInput {
                file_changed: false,
                file_text: Some(""),
                file_parses: true,
                db_text: &db_text,
                last_written: "",
                last_seen_file: "",
            }),
            TickAction::WriteFile
        );
    }
}
