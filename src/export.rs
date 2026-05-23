use std::path::PathBuf;

use crate::CliError;

pub(crate) async fn run(output: Option<PathBuf>) -> Result<(), CliError> {
    let pool = db::connect_from_env().await?;
    let yaml = config::export_yaml(&pool).await?;
    let path = output.unwrap_or_else(default_filename);
    std::fs::write(&path, yaml)?;
    println!("Wrote {}", path.display());
    Ok(())
}

fn default_filename() -> PathBuf {
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
    PathBuf::from(format!("config-{ts}.yaml"))
}
