use std::io::ErrorKind;

use laravel::console::{Console, command};
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;

use super::document::ConfigFile;

/// Export resources, fields and permissions to a TOML file.
#[command("config:export")]
pub async fn export_config(
    /// Where to write the file. Defaults to `CHARTER_EXPORT_PATH`, then `charter.toml`.
    #[arg(long)]
    path: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let path = super::resolve_path(path, "CHARTER_EXPORT_PATH")?;
    let toml = ConfigFile::from_database()
        .await?
        .to_toml()
        .map_err(laravel::Error::msg)?;

    let mut file = match OpenOptions::new().write(true).create_new(true).open(&path).await {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            return Err(laravel::Error::msg(format!(
                "{} already exists and will not be overwritten",
                path.display()
            )));
        }
        Err(error) => {
            return Err(laravel::Error::msg(format!(
                "could not write {}: {error}",
                path.display()
            )));
        }
    };

    file.write_all(toml.as_bytes()).await?;
    file.flush().await?;

    console.success(format!("Exported configuration to {}", path.display()));

    Ok(())
}
