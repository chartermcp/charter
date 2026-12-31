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
            ("CHARTER_TRUSTED_PROXIES", ""),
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
            ("CHARTER_REVEAL_SECRETS", "false"),
            ("CHARTER_DOCS_CACHE_TTL", "30"),
            ("CHARTER_PRUNE_AFTER_DAYS", "30"),
            ("CHARTER_DISABLE_LLMS", "false"),
            ("CHARTER_LLMS_TITLE", ""),
            ("CHARTER_LLMS_SUMMARY", ""),
            ("CHARTER_LLMS_PATH", ""),
            ("CHARTER_LLMS_FULL_PATH", ""),
            // Keep Assistant independent of provider keys in the developer's local `.env`.
            ("CHARTER_DISABLE_AI", "false"),
            ("CHARTER_AI_KEY_OVERRIDE", "false"),
            ("CHARTER_AI_DISABLED_PROVIDERS", ""),
            ("AI_PROVIDER", "openai"),
            ("OPENAI_API_KEY", "env-openai-key"),
            ("ANTHROPIC_API_KEY", ""),
            ("GEMINI_API_KEY", ""),
            ("XAI_API_KEY", ""),
            ("LARAVEL_CLOUD_MODEL_GATEWAY_API_KEY", ""),
            ("OLLAMA_API_KEY", ""),
            ("OLLAMA_URL", ""),
            ("FEATURE_STORE", "memory"),
            ("INERTIA_SSR", "false"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("CHARTER_WEBHOOK_SECRET", "testing-webhook-secret"),
            ("SEARCH_ENGINE", "database"),
            ("SESSION_DRIVER", "memory"),
            ("SMS_SENDER", "log"),
            ("WORKFLOW_STORE", "memory"),
        ])
        .refresh_database()
}
