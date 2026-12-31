use laravel::testing::prelude::*;

fn without_cache_store() -> Application {
    app::testing::configure().with_env("CACHE_STORE", "").create()
}

#[laravel::test(app = without_cache_store)]
async fn the_cache_defaults_to_the_database_store(app: Application) {
    assert_eq!(app.config().cache.default, "database");
}

#[laravel::test]
async fn an_explicit_cache_store_is_kept(app: Application) {
    assert_eq!(app.config().cache.default, "memory");
}
