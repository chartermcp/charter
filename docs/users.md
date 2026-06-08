# Users & Authentication

This document describes the user-facing authentication API and the environment
variables that control password requirements and sign-up behavior.

All endpoints are mounted under **`/api/auth`**. Requests send a JSON body;
responses are [JSON:API](https://jsonapi.org/) documents with the content type
`application/vnd.api+json`. Successful responses carry a top-level `data` object
(and sometimes `meta` / `included`); errors carry a top-level `errors` array.

## Credentials

Two credential types are issued:

- **Session cookie** — a signed, HTTP-only cookie (`snaapi_auth_session_token`)
  set by sign-up / sign-in and cleared by sign-out. Browsers send it
  automatically.
- **API key** — a bearer token of the form `sna_…`, sent as
  `Authorization: Bearer sna_…`. Intended for CLI/script callers. The plaintext
  is shown **once** at creation; only a hash is stored.

Endpoints marked **Auth: required** accept either credential.

## Endpoints

### Sign up — `POST /api/auth/sign-up/email`

Auth: none. Gated by `ENABLE_EMAIL_PASSWORD_LOGIN` and `ENABLE_PASSWORD_SIGNUP`
(see [Configuration](#configuration)).

Request body:

| Field         | Type             | Required | Notes                                            |
|---------------|------------------|----------|--------------------------------------------------|
| `name`        | string           | yes      | Must be non-empty.                               |
| `email`       | string           | yes      | Normalized to lowercase; must be a valid email.  |
| `password`    | string           | yes      | Checked against the [password policy](#password-policy). |
| `callbackURL` | string \| null   | no       | Echoed back as `meta.url` for a post-signup redirect. |

```json
{ "name": "Ada Lovelace", "email": "ada@example.com", "password": "Sup3r$ecret" }
```

Response `200 OK` — creates the user, opens a session (sets `Set-Cookie`), and
mints an initial API key. The API key plaintext is returned **once** in
`meta.apiKey`:

```json
{
  "data": { "type": "user", "id": "<uuid>", "attributes": { "name": "Ada Lovelace", "email": "ada@example.com", "...": "..." } },
  "meta": {
    "token": "<session-token>",
    "apiKey": "sna_…",
    "session": { "...": "..." },
    "url": null
  }
}
```

Errors: `403 FORBIDDEN` (sign-up disabled), `400 BAD_REQUEST` (invalid `email`
or `name`, or duplicate email — returned identically to avoid account
enumeration), `422 Validation Error` (password fails the policy; see below).

### Sign in — `POST /api/auth/sign-in/email`

Auth: none. Gated by `ENABLE_EMAIL_PASSWORD_LOGIN`.

| Field         | Type           | Required | Notes                                                       |
|---------------|----------------|----------|-------------------------------------------------------------|
| `email`       | string         | yes      |                                                             |
| `password`    | string         | yes      |                                                             |
| `rememberMe`  | boolean        | no       | `false` issues a transient 24h session; otherwise `session_ttl`. |
| `callbackURL` | string \| null | no       | Echoed back as `meta.url`.                                  |

Response `200 OK` — opens a session (sets `Set-Cookie`):

```json
{
  "data": { "type": "user", "id": "<uuid>", "attributes": { "...": "..." } },
  "meta": { "token": "<session-token>", "session": { "...": "..." }, "redirect": false, "url": null }
}
```

Errors: `401 INVALID_CREDENTIALS` for an unknown email **or** a wrong password
(no enumeration), `403 FORBIDDEN` if email/password login is disabled.

### Sign out — `POST /api/auth/sign-out`

Auth: none (a request without a session is a no-op). Deletes the session row and
clears the cookie. Always `200 OK`:

```json
{ "data": null, "meta": { "success": true } }
```

### Get session — `GET /api/auth/get-session`

Auth: session cookie. Returns the active session with the user under `included`,
or `{ "data": null }` when there is no valid session.

```json
{
  "data": {
    "type": "session", "id": "<uuid>", "attributes": { "...": "..." },
    "relationships": { "user": { "data": { "type": "user", "id": "<uuid>" } } }
  },
  "included": [{ "type": "user", "id": "<uuid>", "attributes": { "...": "..." } }]
}
```

### Change password — `POST /api/auth/change-password`

Auth: session cookie.

| Field                 | Type    | Required | Notes                                                  |
|-----------------------|---------|----------|--------------------------------------------------------|
| `currentPassword`     | string  | yes      | Verified against the stored hash.                      |
| `newPassword`         | string  | yes      | Checked against the [password policy](#password-policy). |
| `revokeOtherSessions` | boolean | no       | When `true`, deletes the caller's other sessions.      |

Response `200 OK`:

```json
{ "data": { "type": "user", "id": "<uuid>", "attributes": { "...": "..." } }, "meta": { "token": "<session-token>" } }
```

Errors: `401 UNAUTHENTICATED` (no session), `401 SESSION_EXPIRED`,
`401 INVALID_CREDENTIALS` (wrong `currentPassword`), `422 Validation Error`
(`newPassword` fails the policy).

### Who am I — `GET /api/auth/whoami`

Auth: required (cookie or bearer). Returns the authenticated user, including a
parsed `roles` array:

```json
{
  "data": {
    "type": "user", "id": "<uuid>",
    "attributes": { "name": "Ada", "email": "ada@example.com", "emailVerified": false, "role": "user", "roles": ["user"] }
  }
}
```

### Issue API token — `POST /api/auth/token`

Auth: none (exchanges email + password for a fresh API key). Brute-force
protected: after 5 failed attempts per email/IP within 15 minutes it returns
`429` with a `Retry-After` header before any password hashing.

| Field         | Type          | Required | Notes                                        |
|---------------|---------------|----------|----------------------------------------------|
| `email`       | string        | yes      |                                              |
| `password`    | string        | yes      |                                              |
| `permissions` | object \| null| no       | Stored verbatim on the new key.              |

Response `200 OK` — the API key plaintext is in `meta.token`:

```json
{
  "data": { "type": "apiKey", "id": "<uuid>", "attributes": { "name": "Token - …", "prefix": "sna", "start": "sna_ab" } },
  "meta": { "token": "sna_…", "user": { "id": "<uuid>", "email": "ada@example.com", "role": "user", "roles": ["user"], "...": "..." } }
}
```

Errors: `400 BAD_REQUEST` (missing email/password), `401 INVALID_CREDENTIALS`,
`429 RATE_LIMITED`.

### Create API key — `POST /api/auth/api-key`

Auth: required. Mints a new key for the caller.

| Field         | Type            | Required | Notes                                |
|---------------|-----------------|----------|--------------------------------------|
| `name`        | string \| null  | no       | Human label.                         |
| `expiresAt`   | RFC 3339 string | no       | Absolute expiry; omit for no expiry. |
| `permissions` | object \| null  | no       | Stored verbatim.                     |

Response `201 Created` — plaintext returned **once** in `meta.key`:

```json
{ "data": { "type": "apiKey", "id": "<uuid>", "attributes": { "...": "..." } }, "meta": { "key": "sna_…" } }
```

### List API keys — `GET /api/auth/api-key`

Auth: required. Returns the caller's keys (no plaintext) as a JSON:API
collection under `data`.

### Revoke API key — `DELETE /api/auth/api-key/{id}`

Auth: required. Deletes the key if it belongs to the caller.

```json
{ "data": null, "meta": { "success": true } }
```

Errors: `403 FORBIDDEN` if the key does not exist or is owned by another user
(a single response prevents enumeration).

## Password policy

Passwords supplied to **sign-up** and **change-password** are checked against an
operator-configured policy. Every failed rule is reported together in a single
`422 Unprocessable Entity` response — so a password that is both too short and
missing an uppercase letter returns two error objects, not one.

Each error object points at the offending field via `source.pointer`
(`/data/attributes/password` for sign-up, `/data/attributes/newPassword` for
change-password):

```json
{
  "errors": [
    { "status": "422", "code": "min_length", "title": "Validation Error", "detail": "must be at least 12 characters", "source": { "pointer": "/data/attributes/password" } },
    { "status": "422", "code": "password_uppercase", "title": "Validation Error", "detail": "must contain an uppercase letter", "source": { "pointer": "/data/attributes/password" } }
  ]
}
```

Rule codes:

| Code                 | Triggered when                                                       | Enabled by                   |
|----------------------|----------------------------------------------------------------------|------------------------------|
| `min_length`         | fewer than `PASSWORD_MIN_LENGTH` characters                          | always (default 8)           |
| `password_uppercase` | no uppercase letter                                                  | `PASSWORD_REQUIRE_UPPERCASE` |
| `password_lowercase` | no lowercase letter                                                  | `PASSWORD_REQUIRE_LOWERCASE` |
| `password_number`    | no digit                                                             | `PASSWORD_REQUIRE_NUMBER`    |
| `password_special`   | no special character (any non-alphanumeric, non-whitespace character)| `PASSWORD_REQUIRE_SPECIAL`   |

## Errors

All errors use the JSON:API envelope `{ "errors": [ { status, code, title, detail, source? } ] }`.

| Code                  | HTTP | Meaning                                                  |
|-----------------------|------|----------------------------------------------------------|
| `BAD_REQUEST`         | 400  | Missing or invalid body field (e.g. email/name).         |
| `INVALID_JSON`        | 400  | Body was not valid JSON / wrong content type.            |
| `VALIDATION_ERROR`*   | 422  | One or more password-policy rules failed (see above).    |
| `INVALID_CREDENTIALS` | 401  | Unknown email or wrong password.                         |
| `SESSION_EXPIRED`     | 401  | Session row missing or expired.                          |
| `UNAUTHENTICATED`     | 401  | No session / credential where one is required.           |
| `FORBIDDEN`           | 403  | Action not allowed (sign-up disabled, key not owned).    |
| `RATE_LIMITED`        | 429  | Too many failed `token` attempts; see `Retry-After`.     |

\* Password-policy failures render with `title: "Validation Error"` and the
per-rule `code` values from the table above (`min_length`, `password_uppercase`,
…), one error object per failed rule.

## Configuration

All variables are optional; defaults preserve prior behavior (an 8-character
minimum, no character-class requirements, sign-up enabled). Boolean `REQUIRE_*`
flags are enabled only by the literal value `true`; `ENABLE_*` flags are
disabled only by the literal value `false`.

### Password policy

| Variable                     | Default | Description                                                        |
|------------------------------|---------|--------------------------------------------------------------------|
| `PASSWORD_MIN_LENGTH`        | `8`     | Minimum number of characters (counted as Unicode scalar values).   |
| `PASSWORD_REQUIRE_UPPERCASE` | `false` | Require at least one uppercase letter.                             |
| `PASSWORD_REQUIRE_LOWERCASE` | `false` | Require at least one lowercase letter.                             |
| `PASSWORD_REQUIRE_NUMBER`    | `false` | Require at least one digit.                                        |
| `PASSWORD_REQUIRE_SPECIAL`   | `false` | Require at least one special (non-alphanumeric, non-whitespace) character. |
| `ENABLE_PASSWORD_SIGNUP`     | `true`  | Set to `false` to reject **new** sign-ups (existing users may still sign in). |

`ENABLE_PASSWORD_SIGNUP` vs `ENABLE_EMAIL_PASSWORD_LOGIN`: the former gates only
`POST /sign-up/email`, leaving `POST /sign-in/email` working — an "invite-only"
mode. The latter (below) gates **both** sign-up and sign-in. With both set, a
request to a disabled endpoint returns `403 FORBIDDEN`.

### Related auth settings

| Variable                      | Default   | Description                                                     |
|-------------------------------|-----------|-----------------------------------------------------------------|
| `ENABLE_EMAIL_PASSWORD_LOGIN` | `true`    | When `false`, both sign-up and sign-in return `403`.            |
| `REQUIRE_EMAIL_VERIFICATION`  | `false`   | When `true`, sign-in rejects unverified accounts.               |
| `SESSION_TTL_SECONDS`         | `604800`  | Lifetime of a fresh session (default 7 days).                   |
| `SNAAPI_DEFAULT_ROLE`         | `user`    | Role assigned to newly created users.                           |
