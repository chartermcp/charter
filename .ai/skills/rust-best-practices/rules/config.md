# Configuration best practices

## Load configuration once at startup

Parse environment variables, config files, or secret managers into a strongly typed `Config` struct at application startup. Fail fast if required values are missing or invalid.

```rust
#[derive(Deserialize, Debug)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    #[serde(default)]
    pub log_level: String,
}

impl Config {
    pub fn from_env() -> Result<Self, config::ConfigError> {
        config::Config::builder()
            .add_source(config::Environment::default())
            .build()?
            .try_deserialize()
    }
}
```

## Prefer environment variables for secrets and environment-specific values

Keep secrets out of source control. Use `.env` only for local development (and load it optionally). In production, inject via the orchestrator or secret manager.

## Do not call `std::env::var` deep in the call stack

Read configuration at the composition root and pass the needed values (or a reference to the config) down. Avoid repeated environment lookups inside hot paths or library code.

## Provide sensible defaults only when safe

Use `#[serde(default)]` or `Option` for optional settings. Document which values have defaults and why.
