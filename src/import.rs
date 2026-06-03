use std::path::Path;

use crate::CliError;

pub(crate) async fn run(path: &Path) -> Result<(), CliError> {
    let cfg = config::from_path(path)?;
    let pool = db::connect_from_env().await?;
    db::ensure_schema(
        &pool,
        &[webhooks::STATEMENTS, fields::STATEMENTS, ledger::STATEMENTS],
    )
    .await?;
    config::import(&pool, &cfg).await?;
    println!(
        "Imported {} resource(s), {} field(s), {} permission(s), {} webhook(s) from {}",
        cfg.resources.len(),
        cfg.fields.len(),
        cfg.permissions.len(),
        cfg.webhooks.len(),
        path.display(),
    );
    Ok(())
}
