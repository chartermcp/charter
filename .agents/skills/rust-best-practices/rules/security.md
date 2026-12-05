# Security best practices

## Validate and sanitize input at the boundary

Parse and validate all external input (request bodies, query parameters, headers, file uploads) before using it. Prefer typed deserializers (`serde`) with validation (`validator` crate or custom checks) over stringly-typed handling.

```rust
#[derive(Deserialize, Validate)]
pub struct CreateUser {
    #[validate(email)]
    email: String,
    #[validate(length(min = 8))]
    password: String,
}
```

## Never log or expose secrets

Do not log passwords, tokens, API keys, or other secrets. Use structured logging that redacts sensitive fields. Prefer environment variables or a secret manager over hard-coded values.

## Use prepared statements / parameterized queries

Always use parameterized queries (sqlx, diesel, etc.). Never interpolate user input into SQL strings.

```rust
// Safe
sqlx::query("SELECT * FROM users WHERE email = $1")
    .bind(&email)
    .fetch_optional(&pool)
    .await?;

// Unsafe — never do this
// format!("SELECT * FROM users WHERE email = '{}'", email)
```

## Authenticate and authorize explicitly

Check authentication (session, JWT, API key) and authorization (ownership, roles) in middleware or early in the handler. Do not rely on client-supplied user IDs without verification.

## Hash passwords with a modern algorithm

Use `argon2` (preferred) or `bcrypt` via established crates. Never store plain-text passwords. Use a unique salt per password (handled by the crate).

## Limit upload size and type

Enforce maximum body size at the framework level. Validate file content types and extensions when accepting uploads. Store uploads outside the web root or in object storage.

## Use HTTPS and secure headers in production

Terminate TLS properly. Set security-related headers (or rely on a reverse proxy) for production deployments. Avoid serving mixed content.
