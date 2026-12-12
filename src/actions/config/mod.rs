//! Importing and exporting the TOML config file: resources, fields, bindings and permissions.

mod document;
mod sync;
mod validate;

use document::ConfigFile;
pub use sync::{Change, Op, Plan, Subject};

/// A config file checked against the database, with the changes importing it would make.
pub struct Import {
    desired: ConfigFile,
    pub plan: Plan,
}

impl Import {
    /// Parse and validate `text`, then work out what importing it would change. Nothing is written.
    ///
    /// `source` names the text in parse errors, such as the file path.
    pub async fn prepare(text: &str, source: &str, prune: bool) -> laravel::Result<Self> {
        let mut desired = ConfigFile::parse(text)
            .map_err(|error| laravel::Error::msg(format!("could not parse {source}: {error}")))?;

        let current = ConfigFile::from_database().await?;
        validate::validate(&mut desired, &current, prune).await?;

        let plan = sync::plan(&desired, &current, prune).await?;

        Ok(Self { desired, plan })
    }

    pub async fn apply(&self) -> laravel::Result<()> {
        sync::apply(&self.desired, &self.plan).await
    }
}

/// The whole registry as TOML.
pub async fn export() -> laravel::Result<String> {
    ConfigFile::from_database()
        .await?
        .to_toml()
        .map_err(laravel::Error::msg)
}
