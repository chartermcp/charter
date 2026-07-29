use crate::output;

/// Example invocations appended to the end of the long help output.
const EXAMPLES: &str = "\
Examples:
  charter import --path examples/config.yaml
  charter import --path ./charter.toml
  CHARTER_CONFIG_PATH=./charter.yaml charter import";

/// Import a configuration file into the database
///
/// Reads a YAML or TOML file describing resources, fields, permissions, and
/// webhooks, applies the database schema if it isn't already there, then
/// upserts those definitions into the database named by DATABASE_URL.
///
/// Re-running with an edited file applies the changes, so this is the way to
/// evolve an API definition. A summary of what was imported is printed on
/// success.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ImportArgs {
    /// Path to the YAML or TOML configuration file
    // CHARTER_CONFIG_PATH names what the file is - a Charter configuration file
    // - rather than the flag or the command. CHARTER_PATH is too easily
    // confused with the system PATH, and CHARTER_IMPORT_PATH would keep a
    // future `export --path` from sharing the same variable.
    //
    // `path` is required (not an Option, no default) and clap treats an
    // env-supplied value as satisfying that requirement, so with
    // CHARTER_CONFIG_PATH set, `charter import` runs with no arguments at all.
    // That is intended.
    #[arg(long, value_name = "PATH", env = "CHARTER_CONFIG_PATH")]
    path: std::path::PathBuf,
}

impl ImportArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        let database_url = crate::settings::database_url()?;

        let Some(path) = self.path.to_str() else {
            return Err(std::io::Error::other(format!(
                "path is not valid UTF-8: {}",
                self.path.display()
            )));
        };

        let cfg = match config::from_path(path) {
            Ok(cfg) => cfg,
            Err(e) => {
                return Err(std::io::Error::new(std::io::ErrorKind::Other, e));
            }
        };

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;

            db::ensure_schema(&pool, &[ledger::STATEMENTS])
                .await
                .map_err(std::io::Error::other)?;

            // Status, not result: same reasoning as `migrate` — this line
            // confirms a precondition, it isn't the thing `import` was
            // invoked to produce.
            output::status(format_args!("Database schema initialized"))?;
            let _import = match config::import(&pool, &cfg).await {
                Ok(import) => import,
                Err(e) => {
                    return Err(std::io::Error::new(std::io::ErrorKind::Other, e));
                }
            };

            // Result, not status: this summary is the closest thing `import`
            // has to a machine-readable deliverable — the report of what
            // actually changed — so unlike the schema line above, it stays on
            // stdout.
            output::result(format_args!(
                "Imported the following:\n\t{} resource(s)\n\t{} field(s)\n\t{} permission(s)\n\t{} webhook(s)\nFrom {}",
                cfg.resources.len(),
                cfg.fields.len(),
                cfg.permissions.len(),
                cfg.webhooks.len(),
                self.path.display(),
            ))?;

            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    #[test]
    fn the_derive_is_well_formed() {
        <ImportArgs as clap::Args>::augment_args(clap::Command::new("import")).debug_assert();
    }
}
