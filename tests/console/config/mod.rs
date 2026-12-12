use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

mod exhaustive;
mod export;
mod import;

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Uses every option the importer understands. See `exhaustive.rs`.
pub const FULL: &str = include_str!("full.toml");

pub const SAMPLE: &str = r#"
[[fields]]
name = "title"
type = "string"
displayName = "Title"

[[fields]]
name = "status"
type = "enum"
enumValues = ["draft", "published"]

[[fields]]
name = "author_id"
type = "relation"
relations = { resource = "auth_users", type = "many-to-one", name = "author" }

[[resources]]
name = "posts"
description = "Blog posts"
enabled = true
fields = [
  { field = "title", required = true, sortable = true, searchable = true, validations = { max_length = 200 } },
  { field = "status", defaultValue = "draft" },
  { field = "author_id", required = true },
]

[[permissions]]
resourceName = "posts"
role = "user"
action = "read"
fields = ["id", "title", "author_id"]
filters = [{ field = "author_id", operator = "eq", claim = "id" }]
"#;

/// A config path in the temp directory that is removed when the test ends.
pub struct TempConfig(PathBuf);

impl TempConfig {
    /// A path with nothing at it yet.
    pub fn missing() -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!("charter-test-{}-{id}.toml", std::process::id())))
    }

    pub fn with(contents: &str) -> Self {
        let config = Self::missing();
        config.write(contents);
        config
    }

    pub fn write(&self, contents: &str) {
        std::fs::write(&self.0, contents).expect("temp config should be writable");
    }

    pub fn read(&self) -> String {
        std::fs::read_to_string(&self.0).expect("temp config should exist")
    }

    pub fn import(&self, flags: &str) -> String {
        format!("config:import --path {} {flags}", self.0.display())
    }

    pub fn export(&self) -> String {
        format!("config:export --path {}", self.0.display())
    }
}

impl Drop for TempConfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
