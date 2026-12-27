use std::collections::HashMap;

use laravel::config::Env;

/// Snapshot of the application environment so webhook secrets can be read by name.
///
/// Laravel keeps `with_env` overrides and `.env` on [`Env`], not always on `std::env`.
#[derive(Clone, Debug, Default)]
pub struct WebhookEnv {
    vars: HashMap<String, String>,
}

impl WebhookEnv {
    pub fn capture(env: &Env) -> Self {
        let mut vars = HashMap::new();

        for (key, value) in std::env::vars() {
            if !value.is_empty() {
                vars.insert(key, value);
            }
        }

        for key in env_keys(env) {
            if let Some(value) = env.get::<String>(&key).filter(|value| !value.is_empty()) {
                vars.insert(key, value);
            }
        }

        Self { vars }
    }

    pub fn get(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }
}

/// `Env` prints its variable names and hides values.
fn env_keys(env: &Env) -> Vec<String> {
    let rendered = format!("{env:?}");
    let Some(list) = rendered.split("vars: [").nth(1).and_then(|rest| rest.split(']').next()) else {
        return Vec::new();
    };

    list.split(',')
        .map(|part| part.trim().trim_matches('"').to_string())
        .filter(|key| !key.is_empty())
        .collect()
}
