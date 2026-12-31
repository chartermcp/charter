`charter new` copies `.env.example` to `.env`. A variable already set in your shell beats the same key in the file.

## Common paths

| Goal | Variables to set |
| --- | --- |
| Reach Postgres | `DATABASE_URL` |
| Public URL | `APP_URL` |
| Encrypt cookies and sessions | `APP_KEY` |
| Listen in a container | `SERVER_HOST=0.0.0.0` |
| Terminate TLS on Charter | `SERVER_TLS_CERT` |
| Export traces | `OTEL_EXPORTER_OTLP_ENDPOINT` |

## Application

| Variable | Default | Effect |
| --- | --- | --- |
| `APP_NAME` | `Charter` | Display name |
| `APP_ENV` | `local` | `local` in development, `production` on a public host |
| `APP_KEY` | unset | Generated with `charter key:generate`. Encrypts cookies, sessions, and sensitive field values |
| `APP_PREVIOUS_KEYS` | unset | Comma-separated old `APP_KEY` values used to decrypt after a key change |
| `APP_DEBUG` | unset | Set `false` in production |
| `APP_URL` | `http://localhost:8000` | Public URL |
| `APP_BASE_PATH` | current directory | Directory that holds `resources/views` and `public`. Leave unset for a release binary; Charter unpacks its UI when those directories are missing. Set it in the process environment, not only in `.env`. |
| `SERVER_HOST` | `127.0.0.1` | Bind address |
| `SERVER_PORT` | `8000` | Bind port |
| `SERVER_TLS_CERT` | unset | PEM file path or PEM text for the TLS certificate. When set, that port speaks HTTPS only |
| `SERVER_TLS_KEY` | unset | PEM file path or PEM text for the TLS key. When unset, Charter reads the key from the cert file |
| `SERVER_TLS_CLIENT_CA` | unset | PEM file path or PEM text for the client CA. When set, clients must present a certificate signed by that CA |

Leave the TLS variables unset for plain HTTP. Do that when a reverse proxy or load balancer terminates TLS. See [TLS](/docs/tls).

## Database

| Variable | Effect |
| --- | --- |
| `DB_CONNECTION` | `postgres` |
| `DATABASE_URL` | Postgres URL |

## Cache and queues

| Variable | Default | Effect |
| --- | --- | --- |
| `CACHE_STORE` | `database` when unset | Shared cache for token lookups and locks. The database store keeps CLI revocations visible to `serve` without Redis |
| `QUEUE_CONNECTION` | `database` | Where webhook jobs wait. `sync` runs them inline. `discard` drops them. `charter serve` starts a worker for every other connection |

## Charter runtime

| Variable | Default | Effect |
| --- | --- | --- |
| `CHARTER_AUTO_MIGRATE` | `true` | Run pending migrations on boot |
| `CHARTER_ADMIN_ROLE` | `admin` | Role that unlocks registry tools over `/mcp` |
| `CHARTER_TOKEN_KEY` | derived from `APP_KEY` | 32-byte hex key that signs access tokens |
| `CHARTER_TOKEN_TTL` | `2592000` | Access token lifetime in seconds |
| `CHARTER_TOKEN_CACHE_TTL` | `300` | How long a validated token is cached |
| `CHARTER_REGISTRY_TTL` | `30` | How long a process trusts its registry snapshot |
| `CHARTER_BASE_URL` | unset | Public URL when it differs from `APP_URL` |
| `CHARTER_DISABLE_OPENAPI` | `false` | Hide `/openapi.json`, `/openapi.yaml`, and `/.well-known/api-catalog` |
| `CHARTER_DISABLE_DOCS` | `false` | Hide runtime `/docs` |
| `CHARTER_DISABLE_CONSOLE` | `false` | Hide `/console` |
| `CHARTER_REVEAL_SECRETS` | `false` | Allow reveal requests to return plaintext for sensitive fields. When false or unset, reveal is ignored |
| `CHARTER_DISABLE_AI` | `false` | Turn Assistant off for everyone |
| `CHARTER_AI_KEY_OVERRIDE` | `false` | Ignore saved Assistant keys and use the environment |
| `CHARTER_AI_DISABLED_PROVIDERS` | unset | Comma-separated providers Assistant leaves out |
| `CHARTER_CONFIG_PATH` | `charter.toml` | Default file for `config:import` |
| `CHARTER_EXPORT_PATH` | `charter.toml` | Default file for `config:export` |
| `CHARTER_LICENSE` | unset | Opaque license token. Private hosts may omit it |
| `CHARTER_WEBHOOK_SECRET` | unset | Default HMAC secret for outbound webhooks. `charter new` fills a blank value. A webhook can override it with `secretEnv` |
| `CHARTER_LICENSE_VERIFY_URL` | `https://chartermcp.com/api/licenses/verify` | Endpoint that reports whether the license is valid for the host |
| `CHARTER_PRUNE_AFTER_DAYS` | `30` | Days to keep finished webhook deliveries, expired or revoked tokens, and failed jobs. `0` keeps them forever |
| `CHARTER_TRUSTED_PROXIES` | unset | Comma-separated IPs or CIDR ranges whose `X-Forwarded-*` headers are trusted, or `*` when only your proxy can reach Charter. Login rate limits then see each client's IP |

## Auth

| Variable | Default | Effect |
| --- | --- | --- |
| `CHARTER_ALLOW_SIGNUP` | `false` | Allow `/register`, `POST /api/users`, and SSO first-login create |
| `CHARTER_DEFAULT_ROLE` | unset | Role assigned on sign-up and SSO first-login create. A missing role fails create |
| `CHARTER_AUTH_MODE` | `password` | `password` or `sso` |

SSO client ids and secrets are listed on [SSO](/docs/sso). How to add people is on [Adding users](/docs/invitations).

## Assistant

| Variable | Default | Effect |
| --- | --- | --- |
| `AI_PROVIDER` | unset | Default text provider. When unset, Assistant uses any provider that has a key |
| `ANTHROPIC_API_KEY` | unset | Anthropic key |
| `OPENAI_API_KEY` | unset | OpenAI key |
| `GEMINI_API_KEY` | unset | Gemini key |
| `XAI_API_KEY` | unset | xAI key |
| `OLLAMA_URL` | unset | Offer Ollama and set its base URL |
| `OLLAMA_API_KEY` | unset | Ollama key. Also offers Ollama |

See [Assistant](/docs/assistant).

## Telemetry

| Variable | Default | Effect |
| --- | --- | --- |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | unset | Send traces to an OTLP collector |
| `LOG_LEVEL` | `info` | Log detail |

The full template is `.env.example` in the Charter repository.

## Next steps

- [TLS](/docs/tls)
- [Assistant](/docs/assistant)
- [SSO](/docs/sso)
- [Adding users](/docs/invitations)
- [OpenTelemetry](/docs/opentelemetry)
