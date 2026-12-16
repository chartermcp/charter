use std::io::ErrorKind;

use laravel::console::{Console, command};
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;

use crate::actions::config;
use crate::console::error::{self, CliError, Code};

/// Export resources, fields and permissions to a TOML file.
#[command("config:export")]
pub async fn export_config(
    /// Where to write the file. Defaults to `CHARTER_EXPORT_PATH`, then `charter.toml`.
    #[arg(long)]
    path: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let path = super::resolve_path(path, "CHARTER_EXPORT_PATH")?;
        let toml = config::export().await?;

        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path).await {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                return Err(CliError::new(
                    Code::FileExists,
                    format!("{} already exists and will not be overwritten", path.display()),
                )
                .next_step("Pass a different `--path`, or remove the file first.")
                .into());
            }
            Err(error) => {
                return Err(CliError::new(
                    Code::FileUnwritable,
                    format!("could not write {}: {error}", path.display()),
                )
                .next_step("Check permissions, or create the parent directory.")
                .into());
            }
        };

        file.write_all(toml.as_bytes()).await?;
        file.flush().await?;

        console.success(format!("Exported configuration to {}", path.display()));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
