//! Static path definitions for the always-mounted `/api/auth` router.
//!
//! Mirrors `crates/auth/src/handlers/mod.rs` and `oauth_client/mod.rs` — keep
//! in sync by hand. Request bodies are plain JSON; responses are JSON:API
//! with a deterministic embedded `example` under `content.<media>.example`.

use serde_json::{Map, Value, json};

use crate::schemas;
use crate::schemas::{id_path_parameter, json_request, jsonapi_response};

const TAG: &str = "auth";

/// Stable sample values shared with `crates/docs/src/example.rs` for deterministic docs.
const EXAMPLE_ID: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
const EXAMPLE_TIMESTAMP: &str = "2024-01-01T00:00:00Z";
const EXAMPLE_API_KEY: &str = "crt_x6Cj1tQYpZ3kF8mWvR2uH5sLnB0dGaEe";

/// Append every `/api/auth/*` path. Always emitted, since the auth router is
/// mounted unconditionally by the api crate.
pub(crate) fn add_auth_paths(paths: &mut Map<String, Value>) {
    paths.insert(
        "/api/auth/sign-up/email".to_owned(),
        json!({ "post": sign_up_operation() }),
    );
    paths.insert(
        "/api/auth/sign-in/email".to_owned(),
        json!({ "post": sign_in_operation() }),
    );
    paths.insert("/api/auth/sign-out".to_owned(), json!({ "post": sign_out_operation() }));
    paths.insert(
        "/api/auth/get-session".to_owned(),
        json!({ "get": get_session_operation() }),
    );
    paths.insert(
        "/api/auth/change-password".to_owned(),
        json!({ "post": change_password_operation() }),
    );
    paths.insert(
        "/api/auth/api-key".to_owned(),
        json!({
            "post": api_key_create_operation(),
            "get": api_key_list_operation(),
        }),
    );
    paths.insert(
        "/api/auth/api-key/{id}".to_owned(),
        json!({ "delete": api_key_revoke_operation() }),
    );
    paths.insert("/api/auth/token".to_owned(), json!({ "post": token_operation() }));
    paths.insert("/api/auth/refresh".to_owned(), json!({ "post": refresh_operation() }));
    paths.insert("/api/auth/exchange".to_owned(), json!({ "post": exchange_operation() }));
    paths.insert(
        "/api/auth/whoami".to_owned(),
        json!({
            "get": whoami_operation(),
            "patch": update_whoami_operation(),
        }),
    );
    paths.insert("/api/auth/me".to_owned(), json!({ "delete": delete_me_operation() }));
    paths.insert(
        "/api/auth/oauth/{provider}/authorize".to_owned(),
        json!({ "get": oauth_authorize_operation() }),
    );
    paths.insert(
        "/api/auth/oauth/{provider}/callback".to_owned(),
        json!({ "get": oauth_callback_operation() }),
    );
}

fn sign_up_operation() -> Value {
    json!({
        "summary": "Sign up with email and password",
        "description": "Register a new user. On success the response sets a signed \
            session cookie and returns the user as a JSON:API document; `meta` \
            carries the `session` row and `apiKey` — a bearer credential for \
            API-first clients that is shown **once** and never again. The \
            session token is cookie-only. `callbackURL` is echoed back as \
            `meta.url` so clients can drive a post-signup redirect. \
            Registrations can be disabled by the operator (403). \
            Malformed emails return 422 `invalid_email` (`must be a valid \
            email address`). A sign-up that cannot complete for a well-formed \
            email (including when the address is already registered) returns \
            422 `signup_failed` with detail \"Unable to complete sign-up with \
            this email. Try signing in or use a different email.\" — it does \
            not disclose whether the account exists. Validation \
            `source.pointer` values are flat (`/email`, `/password`, `/name`). \
            Sign-up is rate-limited: 20 attempts per IP per 15 minutes \
            (success or failure, any email), plus per-email failure buckets \
            (5 per 15 minutes, like sign-in/token). Both limits return 429 \
            with `Retry-After`. A later Pro/SMTP \"check your inbox\" flow \
            may replace the taken-address response; it is not available yet.",
        "tags": [TAG],
        "requestBody": json_request(
            json!({
                "type": "object",
                "required": ["name", "email", "password"],
                "properties": {
                    "name": { "type": "string" },
                    "email": { "type": "string", "format": "email" },
                    "password": { "type": "string", "format": "password" },
                    "callbackURL": { "type": ["string", "null"] }
                }
            }),
            json!({
                "name": "Jane Doe",
                "email": "jane@example.com",
                "password": "correct-horse-battery-staple",
                "callbackURL": "/dashboard"
            }),
        ),
        "responses": {
            "200": jsonapi_response(
                "The new user; `meta.apiKey` is the plaintext bearer key (shown once)",
                json!({
                    "type": "object",
                    "required": ["data", "meta"],
                    "properties": {
                        "data": user_resource_schema(),
                        "meta": {
                            "type": "object",
                            "properties": {
                                "apiKey": { "type": "string", "description": "Plaintext API key; only the hash is stored" },
                                "session": session_attributes_schema(),
                                "url": { "type": ["string", "null"], "description": "Echo of the request `callbackURL`" }
                            }
                        }
                    }
                }),
                json!({
                    "data": user_resource_example(),
                    "meta": {
                        "apiKey": EXAMPLE_API_KEY,
                        "session": session_attributes_example(),
                        "url": "/dashboard"
                    }
                }),
            ),
            "400": schemas::error_response("Malformed JSON body"),
            "403": schemas::error_response("Password sign-up is disabled on this instance"),
            "422": schemas::error_response(
                "Validation failed (`invalid_email`, `signup_failed`, missing name, or password policy)"
            ),
            "429": schemas::error_response(
                "Too many sign-up attempts (per-IP budget or per-email failures); see Retry-After"
            ),
        }
    })
}

fn sign_in_operation() -> Value {
    json!({
        "summary": "Sign in with email and password",
        "description": "Authenticate an existing user. On success the response \
            sets a signed session cookie and returns the user; `meta` carries \
            the `session` row. The session token is cookie-only. \
            `rememberMe: false` shortens the session to 24 hours. Unknown \
            email and wrong password return the same 401 (no account \
            enumeration).",
        "tags": [TAG],
        "requestBody": json_request(
            json!({
                "type": "object",
                "required": ["email", "password"],
                "properties": {
                    "email": { "type": "string", "format": "email" },
                    "password": { "type": "string", "format": "password" },
                    "rememberMe": { "type": ["boolean", "null"], "default": true },
                    "callbackURL": { "type": ["string", "null"] }
                }
            }),
            json!({
                "email": "jane@example.com",
                "password": "correct-horse-battery-staple",
                "rememberMe": true
            }),
        ),
        "responses": {
            "200": jsonapi_response(
                "The signed-in user with session metadata",
                json!({
                    "type": "object",
                    "required": ["data", "meta"],
                    "properties": {
                        "data": user_resource_schema(),
                        "meta": {
                            "type": "object",
                            "properties": {
                                "session": session_attributes_schema(),
                                "redirect": { "type": "boolean" },
                                "url": { "type": ["string", "null"] }
                            }
                        }
                    }
                }),
                json!({
                    "data": user_resource_example(),
                    "meta": {
                        "session": session_attributes_example(),
                        "redirect": false,
                        "url": null
                    }
                }),
            ),
            "400": schemas::error_response("Malformed JSON body"),
            "401": schemas::error_response("Invalid credentials"),
            "403": schemas::error_response("Password sign-in is disabled on this instance"),
        }
    })
}

fn sign_out_operation() -> Value {
    json!({
        "summary": "Sign out",
        "description": "Delete the current session (if any) and clear the \
            session cookie. Always returns 200 — a request without a session \
            is a no-op.",
        "tags": [TAG],
        "responses": {
            "200": jsonapi_response(
                "Sign-out confirmation",
                null_data_success_schema(),
                json!({ "data": null, "meta": { "success": true } }),
            ),
        }
    })
}

fn get_session_operation() -> Value {
    json!({
        "summary": "Fetch the current session",
        "description": "Read the signed session cookie and return the active \
            session as a JSON:API document with the user under `included`. \
            Anonymous or expired requests get `{ \"data\": null }` with status \
            200, never an error.",
        "tags": [TAG],
        "responses": {
            "200": jsonapi_response(
                "The active session (or `data: null` when anonymous)",
                json!({
                    "type": "object",
                    "required": ["data"],
                    "properties": {
                        "data": {
                            "type": ["object", "null"],
                            "required": ["type", "id", "attributes"],
                            "properties": {
                                "type": { "type": "string", "const": "session" },
                                "id": { "type": "string", "format": "uuid" },
                                "attributes": session_attributes_schema(),
                                "relationships": { "type": "object" }
                            }
                        },
                        "included": { "type": "array", "items": { "type": "object" } }
                    }
                }),
                json!({
                    "data": {
                        "type": "session",
                        "id": EXAMPLE_ID,
                        "attributes": session_attributes_example(),
                        "relationships": {
                            "user": { "data": { "type": "user", "id": EXAMPLE_ID } }
                        }
                    },
                    "included": [user_resource_example()]
                }),
            ),
        }
    })
}

fn change_password_operation() -> Value {
    json!({
        "summary": "Change the current user's password",
        "description": "Verify `currentPassword` against the stored credential \
            and replace it with `newPassword` (checked against the configured \
            password policy). Requires an active session cookie. \
            `revokeOtherSessions: true` deletes every other session for the \
            user.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "requestBody": json_request(
            json!({
                "type": "object",
                "required": ["currentPassword", "newPassword"],
                "properties": {
                    "currentPassword": { "type": "string", "format": "password" },
                    "newPassword": { "type": "string", "format": "password" },
                    "revokeOtherSessions": { "type": ["boolean", "null"], "default": false }
                }
            }),
            json!({
                "currentPassword": "correct-horse-battery-staple",
                "newPassword": "staple-battery-horse-correct",
                "revokeOtherSessions": true
            }),
        ),
        "responses": {
            "200": jsonapi_response(
                "The user after a successful password change",
                json!({
                    "type": "object",
                    "required": ["data"],
                    "properties": {
                        "data": user_resource_schema()
                    }
                }),
                json!({
                    "data": user_resource_example()
                }),
            ),
            "400": schemas::error_response("Malformed JSON body"),
            "401": schemas::error_response("No active session, or `currentPassword` is wrong"),
            "422": schemas::error_response("`newPassword` fails the password policy"),
        }
    })
}

fn api_key_create_operation() -> Value {
    json!({
        "summary": "Create an API key",
        "description": "Mint a fresh API key for the authenticated caller. The \
            plaintext key is returned **once** in `meta.key` — only its hash is \
            stored, so it cannot be retrieved again. If `expiresAt` is omitted \
            the key never expires.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "requestBody": json_request(
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": ["string", "null"], "description": "Human label for the key" },
                    "expiresAt": { "type": ["string", "null"], "format": "date-time" }
                }
            }),
            json!({
                "name": "CI deploy key",
                "expiresAt": EXAMPLE_TIMESTAMP
            }),
        ),
        "responses": {
            "201": jsonapi_response(
                "The new key; `meta.key` is the plaintext (shown once)",
                json!({
                    "type": "object",
                    "required": ["data", "meta"],
                    "properties": {
                        "data": api_key_resource_schema(),
                        "meta": {
                            "type": "object",
                            "required": ["key"],
                            "properties": {
                                "key": { "type": "string", "description": "Plaintext API key; only the hash is stored" }
                            }
                        }
                    }
                }),
                json!({
                    "data": api_key_resource_example(),
                    "meta": { "key": EXAMPLE_API_KEY }
                }),
            ),
            "400": schemas::error_response("Malformed JSON body"),
            "401": schemas::error_response("Authentication required"),
        }
    })
}

fn api_key_list_operation() -> Value {
    json!({
        "summary": "List the caller's API keys",
        "description": "Every key owned by the authenticated caller. Plaintext \
            is never returned — `start` carries the first characters of the key \
            as a recognition hint.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "responses": {
            "200": jsonapi_response(
                "The caller's API keys",
                json!({
                    "type": "object",
                    "required": ["data"],
                    "properties": {
                        "data": { "type": "array", "items": api_key_resource_schema() }
                    }
                }),
                json!({ "data": [api_key_resource_example()] }),
            ),
            "401": schemas::error_response("Authentication required"),
        }
    })
}

fn api_key_revoke_operation() -> Value {
    json!({
        "summary": "Revoke an API key",
        "description": "Delete one of the caller's API keys. A key that does \
            not exist or belongs to another user returns 403 (never 404, so \
            key ids cannot be enumerated).",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "parameters": [id_path_parameter()],
        "responses": {
            "200": jsonapi_response(
                "Revocation confirmation",
                null_data_success_schema(),
                json!({ "data": null, "meta": { "success": true } }),
            ),
            "401": schemas::error_response("Authentication required"),
            "403": schemas::error_response("The key does not exist or belongs to another user"),
        }
    })
}

fn token_operation() -> Value {
    json!({
        "summary": "Exchange credentials for an API key",
        "description": "Exchange `(email, password)` for a fresh API key without \
            a browser session — the bearer credential for CLI and script \
            callers. The plaintext key is returned once as `meta.token`. After \
            5 failed attempts within 15 minutes the endpoint returns 429 with a \
            `Retry-After` header.",
        "tags": [TAG],
        "requestBody": json_request(
            json!({
                "type": "object",
                "required": ["email", "password"],
                "properties": {
                    "email": { "type": "string", "format": "email" },
                    "password": { "type": "string", "format": "password" }
                }
            }),
            json!({
                "email": "jane@example.com",
                "password": "correct-horse-battery-staple"
            }),
        ),
        "responses": {
            "200": jsonapi_response(
                "The new key descriptor; `meta.token` is the plaintext key (shown once)",
                json!({
                    "type": "object",
                    "required": ["data", "meta"],
                    "properties": {
                        "data": {
                            "type": "object",
                            "required": ["type", "id", "attributes"],
                            "properties": {
                                "type": { "type": "string", "const": "apiKey" },
                                "id": { "type": "string", "format": "uuid" },
                                "attributes": {
                                    "type": "object",
                                    "properties": {
                                        "name": { "type": ["string", "null"] },
                                        "tokenPrefix": { "type": "string" }
                                    }
                                }
                            }
                        },
                        "meta": {
                            "type": "object",
                            "properties": {
                                "token": { "type": "string", "description": "Plaintext API key; only the hash is stored" },
                                "user": { "type": "object" }
                            }
                        }
                    }
                }),
                json!({
                    "data": {
                        "type": "apiKey",
                        "id": EXAMPLE_ID,
                        "attributes": {
                            "name": "Token - 2024-01-01 00:00:00",
                            "tokenPrefix": "crt_x6"
                        }
                    },
                    "meta": {
                        "token": EXAMPLE_API_KEY,
                        "user": {
                            "id": EXAMPLE_ID,
                            "email": "jane@example.com",
                            "name": "Jane Doe",
                            "emailVerified": true,
                            "role": "user",
                            "roles": ["user"]
                        }
                    }
                }),
            ),
            "400": schemas::error_response("Missing email or password"),
            "401": schemas::error_response("Invalid credentials"),
            "429": schemas::error_response("Too many failed attempts; retry after the `Retry-After` header"),
        }
    })
}

fn refresh_operation() -> Value {
    json!({
        "summary": "Refresh a short-lived access token",
        "description": "Requires the opaque session cookie. Returns a fresh \
            PASETO access token in `meta.accessToken` and refreshes the \
            `charter_access_token` cookie. Used by browser clients so `/v1` \
            requests do not need a database auth lookup.",
        "tags": [TAG],
        "responses": {
            "200": jsonapi_response(
                "Fresh access token",
                json!({
                    "type": "object",
                    "required": ["data", "meta"],
                    "properties": {
                        "data": { "type": "null" },
                        "meta": {
                            "type": "object",
                            "properties": {
                                "accessToken": { "type": "string" },
                                "tokenType": { "type": "string", "const": "Bearer" },
                                "expiresAt": { "type": "string", "format": "date-time" }
                            }
                        }
                    }
                }),
                json!({
                    "data": null,
                    "meta": {
                        "accessToken": "v4.local.example",
                        "tokenType": "Bearer",
                        "expiresAt": EXAMPLE_TIMESTAMP
                    }
                }),
            ),
            "401": schemas::error_response("Missing or expired session"),
            "403": schemas::error_response("Banned account"),
        }
    })
}

fn exchange_operation() -> Value {
    json!({
        "summary": "Exchange an API key for an access token",
        "description": "Accepts `Authorization: Bearer crt_…` and returns a \
            short-lived PASETO access token in `meta.accessToken`. Prefer this \
            for `/v1` hot paths; the opaque key remains the long-lived secret.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "responses": {
            "200": jsonapi_response(
                "Fresh access token",
                json!({
                    "type": "object",
                    "required": ["data", "meta"],
                    "properties": {
                        "data": { "type": "null" },
                        "meta": {
                            "type": "object",
                            "properties": {
                                "accessToken": { "type": "string" },
                                "tokenType": { "type": "string", "const": "Bearer" },
                                "expiresAt": { "type": "string", "format": "date-time" }
                            }
                        }
                    }
                }),
                json!({
                    "data": null,
                    "meta": {
                        "accessToken": "v4.local.example",
                        "tokenType": "Bearer",
                        "expiresAt": EXAMPLE_TIMESTAMP
                    }
                }),
            ),
            "400": schemas::error_response("Bearer was an access token, not an API key"),
            "401": schemas::error_response("Invalid or expired API key"),
            "403": schemas::error_response("Banned account"),
        }
    })
}

fn whoami_operation() -> Value {
    json!({
        "summary": "Fetch the authenticated user",
        "description": "Resolve the caller's bearer token or session cookie to \
            its user view, including the parsed `roles` list.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "responses": {
            "200": jsonapi_response(
                "The authenticated user",
                whoami_document_schema(),
                whoami_document_example(),
            ),
            "401": schemas::error_response("Authentication required"),
        }
    })
}

fn update_whoami_operation() -> Value {
    json!({
        "summary": "Update the authenticated user's display name",
        "description": "Set `name` on the caller's `metadata_users` row and \
            return the same whoami body as `GET /api/auth/whoami`. Accepts the \
            session cookie, an API key, or an access token — the same \
            credentials whoami already accepts. Does not change email or \
            role. Writes a `user.updated` ledger entry with `source: \"http\"`.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "requestBody": json_request(
            json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" }
                }
            }),
            json!({ "name": "Augusta" }),
        ),
        "responses": {
            "200": jsonapi_response(
                "The authenticated user after the name change",
                whoami_document_schema(),
                json!({
                    "data": {
                        "type": "user",
                        "id": EXAMPLE_ID,
                        "attributes": {
                            "name": "Augusta",
                            "email": "jane@example.com",
                            "emailVerified": true,
                            "role": "user",
                            "roles": ["user"]
                        }
                    }
                }),
            ),
            "400": schemas::error_response("Malformed JSON body"),
            "401": schemas::error_response("Authentication required"),
            "422": schemas::error_response("`name` is blank or too long"),
        }
    })
}

fn delete_me_operation() -> Value {
    json!({
        "summary": "Delete the authenticated account",
        "description": "Verify `currentPassword` against the stored credential \
            (throttled per user id and client IP, like change-password), then \
            delete the caller's user row. Sessions, API keys, credential \
            accounts, and organization memberships cascade with the user, \
            matching `charter users delete`. `/v1` rows the user owns are \
            left in place; soft-delete those separately (relation dependents \
            follow `relations.onDelete`). Requires authentication (session \
            cookie, API key, or access token) plus the password so a stolen \
            cookie alone cannot remove the account. Clears the session and \
            access cookies on success. Writes `user.deleted` with \
            `source: \"http\"`. Passwordless accounts cannot self-delete over \
            HTTP.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "requestBody": json_request(
            json!({
                "type": "object",
                "required": ["currentPassword"],
                "properties": {
                    "currentPassword": { "type": "string", "format": "password" }
                }
            }),
            json!({ "currentPassword": "correct-horse-battery-staple" }),
        ),
        "responses": {
            "200": jsonapi_response(
                "Account deleted",
                null_data_success_schema(),
                json!({ "data": null, "meta": { "success": true } }),
            ),
            "400": schemas::error_response("Malformed JSON body"),
            "401": schemas::error_response(
                "Authentication required, wrong password, or no password credential"
            ),
            "429": schemas::error_response("Too many failed password attempts"),
        }
    })
}

fn whoami_document_schema() -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": {
                "type": "object",
                "required": ["type", "id", "attributes"],
                "properties": {
                    "type": { "type": "string", "const": "user" },
                    "id": { "type": "string", "format": "uuid" },
                    "attributes": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string" },
                            "email": { "type": "string", "format": "email" },
                            "emailVerified": { "type": "boolean" },
                            "role": { "type": ["string", "null"] },
                            "roles": { "type": "array", "items": { "type": "string" } }
                        }
                    }
                }
            }
        }
    })
}

fn whoami_document_example() -> Value {
    json!({
        "data": {
            "type": "user",
            "id": EXAMPLE_ID,
            "attributes": {
                "name": "Jane Doe",
                "email": "jane@example.com",
                "emailVerified": true,
                "role": "user",
                "roles": ["user"]
            }
        }
    })
}

fn oauth_authorize_operation() -> Value {
    json!({
        "summary": "Start an OAuth sign-in",
        "description": "Browser entry point for social login. Mints a CSRF \
            token and PKCE verifier, stores both in a short-lived signed state \
            cookie, and 302-redirects to the provider's authorization endpoint. \
            `callbackURL` (validated against the trusted-origin allow-list) is \
            where the user lands after the flow completes.",
        "tags": [TAG],
        "parameters": [
            provider_path_parameter(),
            {
                "name": "callbackURL",
                "in": "query",
                "required": false,
                "schema": { "type": "string" }
            }
        ],
        "responses": {
            "302": { "description": "Redirect to the provider's authorization endpoint" },
            "400": schemas::error_response("Unknown or unconfigured provider, or untrusted `callbackURL`"),
        }
    })
}

fn oauth_callback_operation() -> Value {
    json!({
        "summary": "Complete an OAuth sign-in",
        "description": "Provider redirect target. Verifies the CSRF state, \
            exchanges the authorization code (with the PKCE verifier) for \
            tokens, links or creates the local user, mints a session, sets the \
            session cookie, and 302-redirects to the original `callbackURL`. \
            Not called directly by API clients.",
        "tags": [TAG],
        "parameters": [
            provider_path_parameter(),
            {
                "name": "code",
                "in": "query",
                "required": true,
                "schema": { "type": "string" }
            },
            {
                "name": "state",
                "in": "query",
                "required": true,
                "schema": { "type": "string" }
            }
        ],
        "responses": {
            "302": { "description": "Redirect to the `callbackURL` captured at authorize time" },
            "400": schemas::error_response("CSRF state mismatch or missing state cookie"),
            "401": schemas::error_response("The provider rejected the code exchange"),
        }
    })
}

/// `{ data: null, meta: { success } }` — sign-out and key revocation.
fn null_data_success_schema() -> Value {
    json!({
        "type": "object",
        "required": ["data", "meta"],
        "properties": {
            "data": { "type": "null" },
            "meta": {
                "type": "object",
                "required": ["success"],
                "properties": { "success": { "type": "boolean" } }
            }
        }
    })
}

/// JSON:API resource object for a full user row (`database::db::auth::UserRow`
/// serialization — camelCase keys, `id` repeated inside attributes).
fn user_resource_schema() -> Value {
    json!({
        "type": "object",
        "required": ["type", "id", "attributes"],
        "properties": {
            "type": { "type": "string", "const": "user" },
            "id": { "type": "string", "format": "uuid" },
            "attributes": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "format": "uuid" },
                    "name": { "type": "string" },
                    "email": { "type": "string", "format": "email" },
                    "emailVerified": { "type": "boolean" },
                    "image": { "type": ["string", "null"] },
                    "createdAt": { "type": "string", "format": "date-time" },
                    "updatedAt": { "type": "string", "format": "date-time" },
                    "role": { "type": ["string", "null"] },
                    "banned": { "type": ["boolean", "null"] },
                    "banReason": { "type": ["string", "null"] },
                    "banExpires": { "type": ["string", "null"], "format": "date-time" }
                }
            }
        }
    })
}

fn user_resource_example() -> Value {
    json!({
        "type": "user",
        "id": EXAMPLE_ID,
        "attributes": {
            "id": EXAMPLE_ID,
            "name": "Jane Doe",
            "email": "jane@example.com",
            "emailVerified": false,
            "image": null,
            "createdAt": EXAMPLE_TIMESTAMP,
            "updatedAt": EXAMPLE_TIMESTAMP,
            "role": "user",
            "banned": null,
            "banReason": null,
            "banExpires": null
        }
    })
}

/// Attribute object for a session row (`database::db::auth::SessionRow` serialization).
/// The session token is cookie-only and is never serialized on the row.
fn session_attributes_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "string", "format": "uuid" },
            "expiresAt": { "type": "string", "format": "date-time" },
            "createdAt": { "type": "string", "format": "date-time" },
            "updatedAt": { "type": "string", "format": "date-time" },
            "ipAddress": { "type": ["string", "null"] },
            "userAgent": { "type": ["string", "null"] },
            "userId": { "type": "string", "format": "uuid" },
            "impersonatedBy": { "type": ["string", "null"] }
        }
    })
}

fn session_attributes_example() -> Value {
    json!({
        "id": EXAMPLE_ID,
        "expiresAt": "2024-01-08T00:00:00Z",
        "createdAt": EXAMPLE_TIMESTAMP,
        "updatedAt": EXAMPLE_TIMESTAMP,
        "ipAddress": null,
        "userAgent": null,
        "userId": EXAMPLE_ID,
        "impersonatedBy": null
    })
}

/// JSON:API resource object for an API key summary (`ApiKeySummary` in
/// `crates/auth/src/handlers/api_key.rs` — camelCase, no plaintext).
fn api_key_resource_schema() -> Value {
    json!({
        "type": "object",
        "required": ["type", "id", "attributes"],
        "properties": {
            "type": { "type": "string", "const": "apiKey" },
            "id": { "type": "string", "format": "uuid" },
            "attributes": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "format": "uuid" },
                    "name": { "type": ["string", "null"] },
                    "tokenPrefix": { "type": "string", "description": "First characters of the key, as a recognition hint" },
                    "userId": { "type": "string", "format": "uuid", "description": "The user the key belongs to" },
                    "enabled": { "type": "boolean" },
                    "expiresAt": { "type": ["string", "null"], "format": "date-time" },
                    "lastRequest": { "type": ["string", "null"], "format": "date-time" },
                    "requestCount": { "type": "integer", "format": "int64" },
                    "createdAt": { "type": "string", "format": "date-time" },
                    "updatedAt": { "type": "string", "format": "date-time" }
                }
            }
        }
    })
}

fn api_key_resource_example() -> Value {
    json!({
        "type": "apiKey",
        "id": EXAMPLE_ID,
        "attributes": {
            "id": EXAMPLE_ID,
            "name": "CI deploy key",
            "tokenPrefix": "crt_x6",
            "userId": EXAMPLE_ID,
            "enabled": true,
            "expiresAt": null,
            "lastRequest": null,
            "requestCount": 0,
            "createdAt": EXAMPLE_TIMESTAMP,
            "updatedAt": EXAMPLE_TIMESTAMP
        }
    })
}

fn provider_path_parameter() -> Value {
    json!({
        "name": "provider",
        "in": "path",
        "required": true,
        "schema": { "type": "string", "enum": ["github", "google"] }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_spec;

    /// Every auth path key and its verbs, as emitted by `add_auth_paths`.
    const EXPECTED: &[(&str, &[&str])] = &[
        ("/api/auth/sign-up/email", &["post"]),
        ("/api/auth/sign-in/email", &["post"]),
        ("/api/auth/sign-out", &["post"]),
        ("/api/auth/get-session", &["get"]),
        ("/api/auth/change-password", &["post"]),
        ("/api/auth/api-key", &["post", "get"]),
        ("/api/auth/api-key/{id}", &["delete"]),
        ("/api/auth/token", &["post"]),
        ("/api/auth/refresh", &["post"]),
        ("/api/auth/exchange", &["post"]),
        ("/api/auth/whoami", &["get", "patch"]),
        ("/api/auth/me", &["delete"]),
        ("/api/auth/oauth/{provider}/authorize", &["get"]),
        ("/api/auth/oauth/{provider}/callback", &["get"]),
    ];

    #[test]
    fn auth_paths_always_present() {
        for include_registry in [false, true] {
            let spec = build_spec(&[], &[], &[], include_registry);
            for (path, verbs) in EXPECTED {
                for verb in *verbs {
                    assert!(
                        spec["paths"][path][verb].is_object(),
                        "expected {verb} {path} (include_registry={include_registry})"
                    );
                }
            }
        }
    }

    #[test]
    fn signup_request_documents_schema_and_example() {
        let spec = build_spec(&[], &[], &[], false);
        let body = &spec["paths"]["/api/auth/sign-up/email"]["post"]["requestBody"];
        let content = &body["content"][schemas::JSON_MEDIA_TYPE];
        let required = content["schema"]["required"].as_array().unwrap();
        let required: Vec<&str> = required.iter().filter_map(Value::as_str).collect();
        assert_eq!(required, vec!["name", "email", "password"]);
        for key in ["name", "email", "password"] {
            assert!(
                content["example"][key].is_string(),
                "request example must carry `{key}`"
            );
        }
    }

    #[test]
    fn auth_responses_embed_examples() {
        let spec = build_spec(&[], &[], &[], false);

        let signin = &spec["paths"]["/api/auth/sign-in/email"]["post"]["responses"]["200"];
        let example = &signin["content"][schemas::JSONAPI_MEDIA_TYPE]["example"];
        assert!(
            example["meta"].get("token").is_none(),
            "sign-in example must not embed the session token"
        );
        assert!(example["meta"]["session"].is_object());
        assert_eq!(example["data"]["type"].as_str(), Some("user"));

        let create = &spec["paths"]["/api/auth/api-key"]["post"]["responses"]["201"];
        let example = &create["content"][schemas::JSONAPI_MEDIA_TYPE]["example"];
        assert!(example["meta"]["key"].is_string());
    }

    #[test]
    fn auth_errors_ref_error_document() {
        let spec = build_spec(&[], &[], &[], false);
        let unauthorized = &spec["paths"]["/api/auth/sign-in/email"]["post"]["responses"]["401"];
        assert_eq!(
            unauthorized["content"][schemas::JSONAPI_MEDIA_TYPE]["schema"]["$ref"].as_str(),
            Some("#/components/schemas/ErrorDocument")
        );

        assert!(spec["paths"]["/api/auth/token"]["post"]["responses"]["429"].is_object());
        let signup = &spec["paths"]["/api/auth/sign-up/email"]["post"];
        assert!(signup["responses"]["429"].is_object());
        let signup_desc = signup["description"].as_str().unwrap_or_default();
        assert!(
            signup_desc.contains("signup_failed"),
            "sign-up description should document signup_failed"
        );
        assert!(
            signup_desc.contains("Unable to complete sign-up with this email"),
            "sign-up description should include signup_failed detail"
        );
        assert!(
            signup_desc.contains("20 attempts per IP"),
            "sign-up description should document the per-IP attempt budget"
        );
        assert!(
            signup_desc.contains("invalid_email"),
            "sign-up description should keep invalid_email for malformed addresses"
        );
        let revoke = &spec["paths"]["/api/auth/api-key/{id}"]["delete"]["responses"];
        assert!(revoke["403"].is_object());
        assert!(revoke["404"].is_null(), "revoke must not document a 404");
    }

    #[test]
    fn oauth_ops_are_redirects() {
        let spec = build_spec(&[], &[], &[], false);
        for path in [
            "/api/auth/oauth/{provider}/authorize",
            "/api/auth/oauth/{provider}/callback",
        ] {
            let op = &spec["paths"][path]["get"];
            assert!(op["requestBody"].is_null(), "{path} takes no body");
            let redirect = &op["responses"]["302"];
            assert!(redirect["description"].is_string());
            assert!(redirect["content"].is_null(), "{path} 302 must be description-only");
        }
    }

    #[test]
    fn authenticated_ops_require_bearer() {
        let spec = build_spec(&[], &[], &[], false);
        for (path, verb) in [
            ("/api/auth/api-key", "post"),
            ("/api/auth/api-key", "get"),
            ("/api/auth/api-key/{id}", "delete"),
            ("/api/auth/whoami", "get"),
            ("/api/auth/whoami", "patch"),
            ("/api/auth/me", "delete"),
            ("/api/auth/change-password", "post"),
        ] {
            let security = &spec["paths"][path][verb]["security"];
            assert!(
                security[0].get("BearerAuth").is_some(),
                "{verb} {path} must require BearerAuth"
            );
        }
    }
}
