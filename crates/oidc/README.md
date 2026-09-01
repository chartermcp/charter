# oidc

Charter's **control-plane** token validation: OIDC discovery, JWKS caching, and JWT verification. This crate is a *resource server* — it validates access tokens and never obtains them. There is no code exchange, no redirect handling, and no client secret.

Roles are **not** read from the token. The IdP says *who* a caller is; Charter's own `metadata_admins` table decides *whether* they may administer anything. If roles came from a group mapping, whoever could edit that mapping at the IdP could grant themselves control-plane access here.

> Data-plane authentication — end users signing in with email/password, social SSO, session cookies, and `sna_` API keys — is a different system entirely and does not use this crate. See `crates/server/src/services/auth/`.

## The two planes

| | Data plane | Control plane |
| --- | --- | --- |
| Routes | `/v1/{resource}`, `/api/auth/*` | `/v1/metadata/*`, ledger, `/api/admin/*` |
| Identity | `metadata_users`, `metadata_service_accounts` | `metadata_admins` |
| Credential | session cookie **or** `sna_` API key | **bearer JWT only** |
| Configured by | `.env` auth/password settings | the `OIDC_*` variables below |

A session cookie or API key presented to `/v1/metadata` fails because JWT decoding rejects it, whatever role that credential carries. **With `OIDC_ISSUER_URL` unset, the control plane refuses every request** — a missing configuration must never mean "allow".

## Quick start

### 1. No IdP at all — `charter dev`

The fastest path. `charter dev` runs an in-process issuer and needs none of the `OIDC_*` variables:

```sh
charter dev
```

On first run it seeds a `dev@local.host` operator and prints a **randomly generated password once** in the banner. Exchange it for a token:

```sh
curl -sX POST localhost:3000/api/admin/dev-token \
  -H 'content-type: application/json' \
  -d '{"email":"dev@local.host","password":"<from the banner>"}'
# => { "data": {...}, "meta": { "token": "eyJhbGciOiJFUzI1NiIs..." } }

curl -s localhost:3000/v1/metadata/resources -H "authorization: Bearer $TOKEN"
```

`POST /api/admin/dev-token` is mounted **only** when a dev issuer exists, which only `charter dev` can construct — see [The dev issuer](#the-dev-issuer).

### 2. A real IdP — the bundled Keycloak

Exercises the production path: discovery, JWKS fetching, real signatures.

```sh
docker compose --profile keycloak up -d      # waits healthy in ~20-30s
```

Then point Charter at it and create the matching operator:

```sh
# .env
OIDC_ISSUER_URL=http://localhost:8081/realms/charter-dev
OIDC_AUDIENCE=charter-control-plane
```

```sh
charter admin create --email dev@charter.test --name 'Dev Operator'
charter serve
```

Charter **never** creates an operator from a login, so that `admin create` is required — it is the invitation. The row starts unclaimed; the first sign-in with a *verified* matching email claims it and binds `(issuer, subject)` permanently.

Get a token and use it:

```sh
TOKEN=$(curl -s -X POST \
  'http://localhost:8081/realms/charter-dev/protocol/openid-connect/token' \
  -d 'client_id=charter-control-plane&username=dev&password=dev&grant_type=password' \
  | jq -r .access_token)

curl -s localhost:3000/api/admin/whoami -H "authorization: Bearer $TOKEN"
```

`whoami` echoes back the `issuer` and `subject` it authenticated you as, which is the quickest way to tell whether you're holding a dev token or a real one.

## Configuration

| Variable | Default | Purpose |
| --- | --- | --- |
| `OIDC_ISSUER_URL` | _unset_ | Expected `iss`, compared with `==`. **Unset disables the control plane entirely.** Charter appends `/.well-known/openid-configuration` to it. |
| `OIDC_AUDIENCE` | falls back to `OIDC_CLIENT_ID` | Expected `aud`. |
| `OIDC_CLIENT_ID` | _unset_ | Only used as the audience fallback. There is no client secret. |
| `OIDC_JWKS_REFRESH_INTERVAL_SECS` | `900` | How long a fetched key set is served before a refresh is attempted. |
| `OIDC_JWKS_FORCED_REFRESH_COOLDOWN_SECS` | `10` | Minimum gap between *forced* refreshes. See [Key rotation](#key-rotation-and-the-cooldown). |
| `OIDC_MAX_TOKEN_LIFETIME_SECS` | `3600` | Longest lifetime accepted regardless of the `exp` the issuer set. |

An issuer set **without** an audience is refused rather than validated with the audience check skipped: in a shared realm, a token minted for any other client would otherwise be accepted here. Charter logs an error and keeps the control plane closed.

Clock-skew leeway is fixed at 60s and is deliberately not operator-tunable — a generous leeway is its own vulnerability.

## What `verify` checks

In order, and the order matters:

| Check | Failure | Why |
| --- | --- | --- |
| `alg` is in the allow-list (`RS256`, `ES256`) | `UnsupportedAlgorithm` | Applied to the header *before* any key is fetched, so a hostile `alg` never reaches the verifier. An HMAC variant here would allow the classic confusion attack — a token declaring `HS256` verified with the issuer's *public* key as the shared secret. `alg: none` dies earlier still, at header parse: `jsonwebtoken` has no such algorithm. |
| `kid` present | `MissingKeyId` | Trying every key would mean a key withdrawn during rotation still verified. |
| `kid` resolves to a JWK | `UnknownKeyId` | One forced refetch, subject to the cooldown. |
| Signature | `Invalid` | |
| `iss` exact match | `Invalid` | Never `starts_with` — that would accept `https://idp.example.com.evil.test`. Trailing slashes are normalized once at config load so the comparison can stay `==`. |
| `aud` exact match | `Invalid` | The confused-deputy defense. |
| `exp` / `nbf`, 60s leeway | `Invalid` | |
| `exp`, `iss`, `aud`, `sub` all present | `Invalid` | `aud` and `iss` are only *checked* when required; omitting this would let a token carrying neither claim sail through. |
| Lifetime ≤ `max_token_lifetime` | `LifetimeTooLong` | `exp` is the issuer's opinion. A client misconfigured with a multi-year lifetime shouldn't get a multi-year control-plane credential. |

Discovery adds one more, which is a security check as much as a lookup: **the discovery document must self-identify as the configured issuer** (`IssuerMismatch`). Without it, a redirect — or a copy-pasted issuer URL pointing somewhere unintended — could hand Charter a `jwks_uri` under someone else's control, and every signature would then verify against their keys.

## Configuring your own realm

Three things the bundled `deploy/keycloak/realm-charter-dev.json` gets right that a hand-made Keycloak client usually doesn't. All three were found by decoding a real token, not by reading docs:

1. **The `basic` client scope must be in `defaultClientScopes`.** Keycloak 26 keeps the `sub` mapper there. Without it your access tokens have **no `sub` at all**, and Charter rejects every one of them with a confusing "missing required claim".
2. **Add an audience mapper** (`oidc-audience-mapper`, `included.client.audience` = your client id, `access.token.claim` = true). Without it `aud` is `["account"]` and never matches `OIDC_AUDIENCE`.
3. **`email` and `email_verified` must reach the *access* token.** Keycloak's built-in `email` client scope does this once the scope is a default scope — verified against the running container:

   ```json
   { "iss": "http://localhost:8081/realms/charter-dev",
     "aud": ["charter-control-plane", "account"],
     "sub": "52b0757b-...", "email": "dev@charter.test",
     "email_verified": true, "name": "Dev Operator" }
   ```

   These are needed only to *claim* an unclaimed `metadata_admins` row on first sign-in. Once `(iss, sub)` is bound, email is never consulted again — so a steady-state token doesn't need them, but a first sign-in without a **verified** email will be refused.

A **public** client is correct here. Charter only validates tokens; it never performs a code exchange, so it has no credential of its own at the IdP. The bundled realm also enables direct access grants purely so the `curl` above works.

Any spec-compliant IdP works — Auth0, Okta, Entra ID, Authentik. The requirements are only: RS256 or ES256, a reachable discovery document whose `issuer` matches exactly, `sub` in the access token, and an `aud` you can pin.

## The dev issuer

`DevIssuer` mints tokens locally so `charter dev` needs no IdP. It is safe because of four stacked properties, and the third is the load-bearing one:

1. **Ephemeral keys.** A P-256 keypair generated in memory at construction, never written anywhere. Restarting invalidates every token it issued. (ES256 rather than RS256 precisely because generating one per process start is fast.)
2. **Per-process.** Two `charter dev` instances issue tokens worthless to each other despite sharing an issuer string.
3. **It publishes nothing.** No `/.well-known/openid-configuration`, no JWKS endpoint. The keys leave the process only through `DevIssuer::jwks()` — a Rust call, not HTTP. A misconfigured production deployment therefore *cannot* be pointed at a dev issuer and talked into trusting it.
4. **No default credential.** The seeded dev admin's password is random per instance and printed once.

Two more guards sit outside this crate. `ServerOptions.dev_issuer` is only ever populated by `DevArgs::run` — `serve.rs` explicitly sets `None`, so enabling it in production requires *editing that line*, not setting an env var (env vars leak into prod `.env` files by copy-paste; code doesn't). And `charter dev` refuses to start when `APP_ENV` says production.

Critically, dev tokens go through **the same `Validator::verify`** a Keycloak token does. Only `KeySource` differs. That is what makes "no dev/prod drift" literal rather than aspirational.

```rust
let issuer = oidc::DevIssuer::generate("charter-control-plane")?;
let token  = issuer.mint(&admin_id, &email, &name, Duration::from_secs(3600))?;
let claims = issuer.validator().verify(&token).await?;   // same code path as prod
```

## Library API

```rust
// Production: fetch keys via discovery.
let config    = oidc::OidcConfig::new("https://idp.example.com/realms/charter", "charter");
let validator = oidc::Validator::discovering(config, reqwest::Client::new());
let claims    = validator.verify(token).await?;

// Local / tests: a fixed key set, never fetched over the network.
let validator = oidc::Validator::with_static_keys(config, jwks);
```

| Item | Notes |
| --- | --- |
| `Validator::discovering(config, http)` | `KeySource::Discovery`. Caches the JWKS per validator. |
| `Validator::with_static_keys(config, jwks)` | `KeySource::Static`. Nothing to refresh, so a `kid` miss is final. |
| `Validator::verify(token) -> Result<Claims>` | The single validation path. |
| `Claims` | `iss`, `sub`, `exp`, `iat`, `email`, `email_verified`, `name`. Deliberately small — no roles. |
| `Claims::verified_email() -> Option<&str>` | `Some` only when the address is present **and** `email_verified` is true. Collapses "absent", "unverified", and "not a boolean" into one answer so a caller can't mistake a missing flag for consent. |
| `DevIssuer::generate(audience)` | The `charter dev` issuer. |
| `DevIssuer::generate_for(iss, aud, kid)` | Stand in for a real IdP in tests; distinct `kid`s simulate rotation. |
| `normalize_issuer(s)` | Strips one trailing slash. |
| `ALLOWED_ALGORITHMS` | `[RS256, ES256]`. |

`email_verified` is parsed leniently — a JSON boolean or the strings `"true"` / `"false"`, since the string form is out of spec but common enough that rejecting it would fail the whole token over an unrelated field. Anything else becomes `None`, which reads as unverified: the safe direction.

## Caching behaviour

### Key rotation and the cooldown

An unknown `kid` triggers one forced refetch. The cooldown (10s default) bounds how hard a stream of junk `kid`s can make Charter hammer your IdP — but it applies to *every* forced refetch, so a legitimately rotated key isn't picked up until the window elapses.

This is a deliberate trade-off, not an oversight. Issuers publish new keys before signing with them, so the practical cost is ≤10s of 401s during a rotation. Lower `OIDC_JWKS_FORCED_REFRESH_COOLDOWN_SECS` if your IdP rotates abruptly.

Concurrent callers queue behind a single fetch rather than stampeding the IdP: `refresh` holds the write lock across the request and each waiter re-checks the cooldown on acquiring it.

### IdP outages

A failed refresh is not fatal on its own — the last-known-good key set keeps serving requests, so an IdP blip doesn't take the control plane down with it. But `max_key_staleness` (24h, not env-configurable) is a hard ceiling: past it, cached keys are refused. Without that backstop, a key withdrawn *because it was compromised* would stay trusted forever if the fetch path wedged.

If there is no cache at all and the fetch fails, verification fails. Fail closed.

## Testing

Three tiers, so CI never depends on a container it doesn't start:

| Tier | Where | Runs in CI |
| --- | --- | --- |
| In-process minting | `DevIssuer` + `KeySource::Static`, throughout the suite | yes |
| Mocked discovery | `tests/tests/oidc_discovery.rs` (wiremock serves a discovery document *and* a JWKS, so the `Discovery` path is genuinely exercised) | yes |
| Live Keycloak | `#[ignore]`d at the bottom of the same file | no |

```sh
cargo test -p oidc                                                    # unit tests
cargo test -p integration-tests --test oidc_discovery                  # mocked discovery
docker compose --profile keycloak up -d && \
  cargo test -p integration-tests --test oidc_discovery -- --ignored   # live Keycloak
```

Header-level rejections (`alg: none`, HMAC confusion, missing `kid`) are unit-tested here since they need no key material. Signature, `iss`, `aud`, and expiry negatives live alongside the dev issuer and in the integration suite, where genuinely signed tokens are available.

## Troubleshooting

| Symptom | Likely cause |
| --- | --- |
| Every control-plane request is 401, and startup logged "no OIDC issuer configured" | `OIDC_ISSUER_URL` unset. |
| Startup logged "refusing to validate tokens without an audience check" | `OIDC_ISSUER_URL` set but neither `OIDC_AUDIENCE` nor `OIDC_CLIENT_ID` is. |
| Valid-looking token, 401 | Decode it at [jwt.io](https://jwt.io). Check `sub` exists (the `basic` scope), `aud` matches, and `iss` matches **exactly** including scheme, port, and path. |
| 401 on first sign-in only | No `metadata_admins` row (`charter admin create`), or the token has no verified email. Steady-state sign-ins key on `(iss, sub)` and never look at email. |
| `IssuerMismatch` | The discovery document's own `issuer` differs from `OIDC_ISSUER_URL` — commonly `localhost` vs a container hostname. |
| Keycloak container never reports healthy | Health lives on management port **9000**, not 8080, and needs `KC_HEALTH_ENABLED=true`. The image ships neither `curl` nor `wget`. |
