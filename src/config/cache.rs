use laravel::config::cache::Cache;
use laravel::config::{self, Env};

#[config::section]
fn cache(env: &Env) -> Cache {
    let mut cache = Cache::from_env(env);

    // CLI commands and `serve` run in separate processes, so token revocation needs a shared store...
    if env.get::<String>("CACHE_STORE").is_none() {
        cache.default = "database".to_owned();
    }

    cache
}
