use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            // Keep the suite on a private host even if a developer `.env` points APP_URL elsewhere.
            ("APP_URL", "http://localhost:8000"),
            ("CHARTER_BASE_URL", ""),
            ("APP_DEBUG", "true"),
            ("BCRYPT_ROUNDS", "4"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "memory"),
            // refresh_database already migrates; skip boot-time auto-migrate.
            ("CHARTER_AUTO_MIGRATE", "false"),
            // Keep auth gates independent of the developer's local `.env`.
            ("CHARTER_ALLOW_SIGNUP", "false"),
            ("CHARTER_AUTH_MODE", "password"),
            ("CHARTER_DEFAULT_ROLE", ""),
            ("FEATURE_STORE", "memory"),
            ("INERTIA_SSR", "false"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("SEARCH_ENGINE", "database"),
            ("SESSION_DRIVER", "memory"),
            ("SMS_SENDER", "log"),
            ("WORKFLOW_STORE", "memory"),
        ])
        .refresh_database()
}
