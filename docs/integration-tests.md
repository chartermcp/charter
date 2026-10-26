# Integration test cookbook

This document records every scenario that lived in the removed `tests` workspace
member (`integration-tests`). Use it as a manual or external HTTP checklist. The
Rust harness (`TestApp`) and the scenario binaries are gone; crate-local tests
under `crates/*/tests/` remain.

**Counts at removal:** 46 scenario files, 136 test functions (13 console tests
required `--features pro`).

## Shared setup

### Runtime

| Resource | Detail |
| --- | --- |
| Postgres | Prefer a migrated database. The old harness used `TEST_DATABASE_URL` or started `postgres:17-alpine` via testcontainers. |
| SQLite | Some scenarios used an in-memory or file-backed SQLite pool (`sqlite:./charter.db` is the product default). |
| Binary / server | Run `charter serve` or `charter dev` (or an equivalent HTTP stack) so the paths below resolve. Default listen: `http://127.0.0.1:3000`. |
| Fixture | [`examples/homes.toml`](../examples/homes.toml) — properties / favorites / users registry used by most `/v1` scenarios. |
| Roles in homes | Typical signup roles: `public`, `user`, `agent` (see `signup_homes_roles` in the old harness). |
| Session cookie | Name: `charter_auth_session_token`. Set by sign-up / sign-in (opaque, long-lived refresh material). |
| Access token | Short-lived PASETO v4.local (`v4.local.…`). Returned in `meta.accessToken` on sign-in / refresh / exchange; optional cookie `charter_access_token` (`Max-Age` ≈ TTL). Prefer `Authorization: Bearer <paseto>` on `/v1`. |
| API keys | Prefixed `crt_`. Long-lived; exchange for a PASETO via `POST /api/auth/exchange`, or send raw `crt_` on `/v1` during migration. |
| Admin control plane | `/registry/*` requires an admin Bearer (`admin_since` set). Role name `"admin"` alone is not enough. |
| JSON:API | Data-plane and auth success bodies use `{ "data": ... }`; errors use `{ "errors": [ { "code", ... } ] }`. Registry control-plane bodies are flat JSON, not JSON:API. |

### Common auth bootstrap

```http
POST /api/auth/sign-up/email
Content-Type: application/json

{
  "name": "Alice Example",
  "email": "alice-<uuid>@example.test",
  "password": "correct-horse-battery-staple"
}
```

Cookie jar keeps the session. Mint a key:

```http
POST /api/auth/api-key
Cookie: charter_auth_session_token=<session>
Content-Type: application/json

{ "name": "smoke-test" }
```

Response `201`: `data.type` = `apiKey`, plaintext once under `meta.key`.

Import the homes registry (admin or `charter import config`):

```sh
charter import config --path examples/homes.toml --apply
```

Or equivalent `POST`/`PATCH` under `/registry/*` while authenticated as admin.

---

## Auth plane

Cookie and Bearer authentication under `/api/auth/*`.

### `api_key_flow` (HTTP)

**Setup / resources:** Fresh server; cookie-capable client.

**Requests / steps:**

- POST /api/auth/sign-up/email — `{name,email,password}` → 200 + session cookie
- POST /api/auth/api-key — `{name}` (cookie) → 201, `meta.key` starts with `crt_`
- GET /api/auth/api-key — list keys for session user
- GET /api/auth/whoami — `Authorization: Bearer crt_…` (no cookie) → 200 user
- DELETE /api/auth/api-key/{id} — cookie → `data: null`, `meta.success: true`
- GET /api/auth/whoami — same Bearer → 401 after revoke
- Also: empty/missing name → 422; unknown id DELETE → 404; list after mint shows one row

### `users_banned_is_enforced` (HTTP)

**Setup / resources:** Signed-up user; ban via DB (`users.banned = true`) or admin tooling.

**Requests / steps:**

- POST /api/auth/sign-in/email — banned user → rejected
- POST /api/auth/api-key then ban → subsequent Bearer GET /api/auth/whoami → 401
- Cookie GET /api/auth/whoami after ban → 401

### `auth_middleware_rejection_paths` (HTTP)

**Setup / resources:** Seed resources `notices_anon` (allow anonymous) and `secrets_private` (auth required); fields via registry.

**Requests / steps:**

- GET /api/auth/whoami — missing cookie → anonymous / 401 shape per contract
- GET /api/auth/whoami — forged / bad signed cookie → rejected
- GET /api/auth/whoami — stub/invalid Bearer → rejected
- GET /v1/notices_anon — anonymous OK
- GET /v1/secrets_private — anonymous → 401/403

### `invalid_credentials_do_not_become_anonymous` (HTTP)

**Setup / resources:** Same seeded resources as middleware rejection.

**Requests / steps:**

- Present invalid credentials on a private route — must not fall through to anonymous grants
- GET /v1/secrets_private with bad Bearer → error, not empty anonymous success

### `sign_in_email_lifecycle` (HTTP)

**Setup / resources:** Existing user from sign-up.

**Requests / steps:**

- POST /api/auth/sign-in/email — `{email,password}` → 200 + session cookie
- Optional `rememberMe`
- Wrong password / unknown email → same indistinct error (no user enumeration)
- Throttle / rate limit after repeated failures

### `sign_out_lifecycle` (HTTP)

**Setup / resources:** Session from sign-up.

**Requests / steps:**

- POST /api/auth/sign-out — with cookie → clears session
- Token-scoped sign-out variants
- Anonymous sign-out → 200 no-op

### `sign_up_email_lifecycle` (HTTP)

**Setup / resources:** Empty auth tables for unique emails.

**Requests / steps:**

- POST /api/auth/sign-up/email — valid → 200 JSON:API + Set-Cookie
- Duplicate email → conflict/validation error
- Invalid payloads → 422 with JSON:API errors

### `change_password` (HTTP)

**Setup / resources:** Signed-in user (cookie client).

**Requests / steps:**

- POST /api/auth/change-password — `{currentPassword,newPassword}`
- Policy validated before auth (422 possible even when unauthenticated)
- POST /api/auth/sign-in/email with new password → 200
- GET /api/auth/get-session — still valid or refreshed per rules

### `get_session_lifecycle` (HTTP)

**Setup / resources:** Signed-in and anonymous clients.

**Requests / steps:**

- GET /api/auth/get-session — cookie → session + included user
- GET /api/auth/get-session — no cookie → `{data: null}`

### `token_exchange` (HTTP)

**Setup / resources:** Fresh server; optional `X-Forwarded-For` for throttle buckets.

**Requests / steps:**

- POST /api/auth/sign-up/email
- POST /api/auth/token — `{email,password}` → API key
- GET /api/auth/whoami — Bearer → 200
- Throttle repeated token POSTs by forwarded IP

### `access_token_http_flow` (HTTP)

**Setup / resources:** Fresh server; cookie-capable client; optional `TOKEN_SIGNING_KEY` / `ACCESS_TOKEN_TTL_SECONDS`.

**Requests / steps:**

- POST /api/auth/sign-up/email then POST /api/auth/sign-in/email → 200, session cookie + `charter_access_token` cookie + `meta.accessToken` starting with `v4.local.`
- GET /api/auth/whoami — `Authorization: Bearer <paseto>` (no cookie) → 200
- POST /api/auth/refresh — session cookie only → 200, new `meta.accessToken` (different from sign-in)
- POST /api/auth/api-key then POST /api/auth/exchange — `Authorization: Bearer crt_…` → 200 `meta.accessToken`
- Disable/delete the API key → GET /api/auth/whoami with the prior PASETO → 401
- Ban user or bump `token_version` → outstanding PASETO → 401 on `/api` and `/v1`

### `access_token_runtime_honors_token_version` (Non-HTTP)

**Setup / resources:** In-process Tower `Runtime` with a known 32-byte token key; resource + `reader` permission; user with `token_version`; mint PASETO (`amr=api_key`, `kid`, `tv`).

**Procedure:**

- GET /v1/{resource} with Bearer PASETO → 200 (one SQL: resources + perms + data + `users.tv` / ban + optional `api_keys.kid`)
- Ban user (bumps `tv`) or disable `kid` → same Bearer → 401
- Opaque `crt_` Bearer still works via hash-join fallback during migration

### `oauth_google_flows` (HTTP)

**Setup / resources:** AuthConfig with Google OAuth; wiremock (or real) token/userinfo endpoints.

**Requests / steps:**

- GET /api/auth/oauth/google/authorize → 302 to provider; Set-Cookie OAuth state (encrypted)
- GET /api/auth/oauth/google/callback?code=&state= → session cookie on success
- Account linking when email already signed up via password
- error=access_denied on callback — safe error page (no reflected XSS)

### `callback_state_minted_for_other_provider_rejected` (HTTP)

**Setup / resources:** Google + GitHub OAuth configured; state from one provider.

**Requests / steps:**

- GET /api/auth/oauth/google/authorize — capture state cookie
- GET /api/auth/oauth/github/callback?code=&state=<google-state> → rejected

### `cookies_are_secure_and_httponly_when_configured` (HTTP)

**Setup / resources:** AuthConfig with secure cookie flags enabled.

**Requests / steps:**

- Complete OAuth or sign-up — Set-Cookie must be HttpOnly; Secure when configured

### `concurrent_identical_callbacks_create_exactly_one_account` (HTTP)

**Setup / resources:** Wiremock Google; same code/state raced.

**Requests / steps:**

- Two parallel GET …/callback with identical code+state → exactly one user row

### `oauth_state_cookie_is_encrypted_not_just_signed` (HTTP)

**Setup / resources:** Cookie jar + AuthConfig private key.

**Requests / steps:**

- After authorize, OAuth state cookie value must not be readable as plaintext signed blob; tampering fails callback
- GET …/callback?code=any&state=tampered-state → error

## Data plane `/v1`

JSON:API CRUD against registry resources. Homes fixture unless noted.

### `list_read_authorization` (HTTP)

**Setup / resources:** Import `examples/homes.toml`; roles public / user / agent.

**Requests / steps:**

- GET /v1/properties — each role sees only permitted rows
- GET /v1/favorites — same
- GET /v1/not-a-real-resource → 404

### `property_show_and_field_projection` (HTTP)

**Setup / resources:** Homes + seeded property; agent/user sessions.

**Requests / steps:**

- GET /v1/properties/{id}
- GET /v1/properties?fields=title,price — sparse fieldsets

### `create_validation_and_authorization` (HTTP)

**Setup / resources:** Homes; agent vs public.

**Requests / steps:**

- POST /v1/properties — JSON:API `{data:{type,attributes}}` — validation minLength etc.
- Unauthorized role → 403

### `list_pagination_sort_filter_and_meta` (HTTP)

**Setup / resources:** Homes with several properties.

**Requests / steps:**

- GET /v1/properties?_limit=2
- GET /v1/properties?_limit=2&_offset=2
- GET /v1/properties?_limit=5000 — capped
- GET /v1/properties?_sort=price and `_sort=-price`
- GET /v1/properties?status__eq=active&_limit=1
- Response `meta` pagination fields

### `address_text_filter_variants` (HTTP)

**Setup / resources:** Homes with varied addresses.

**Requests / steps:**

- GET …?address__contains=main
- GET …?address__ilike=%25main%25
- GET …?address__like=%25main%25
- GET …?address__starts_with=456
- GET …?address__ends_with=Ave
- GET …?address__contains=50%25 (literal percent)
- GET …?title__ilike=%25birch%25
- GET …?price__gte=750000&_sort=price

### `patch_and_put_happy_path` (HTTP)

**Setup / resources:** Homes; creatable property id.

**Requests / steps:**

- PATCH /v1/properties/{id} — partial attributes
- PUT /v1/properties/{id} — full replace of writable fields

### `patch_and_put_validation_and_authorization` (HTTP)

**Setup / resources:** Homes; wrong role + invalid attrs.

**Requests / steps:**

- PATCH/PUT with bad validation → 422
- Wrong role → 403

### `delete_lifecycle_and_authorization` (HTTP)

**Setup / resources:** Homes; favorites and properties.

**Requests / steps:**

- DELETE /v1/properties/{id} / /v1/favorites/{id} — soft-delete lifecycle
- Unauthorized delete → 403
- Show after delete → 404

### `include_resolves_relations_across_shapes` (HTTP)

**Setup / resources:** Homes; favorites linked to properties; listed_by relation.

**Requests / steps:**

- GET /v1/properties?include=listed_by
- GET /v1/properties/{id}?include=listed_by
- GET /v1/favorites?include=property_id.listed_by
- Duplicate include keys tolerated
- fields= + include combination

### `include_target_becomes_unreadable` (HTTP)

**Setup / resources:** Homes; revoke permission on included target via POST/PATCH /registry/permissions.

**Requests / steps:**

- GET with include — after target unreadable, sideload omitted / error per contract

### `county_state_relation_include_works` (HTTP)

**Setup / resources:** Custom county/state resources (not homes); admin registry + data.

**Requests / steps:**

- GET /v1/states?include=county_id
- GET /v1/states/{id}?include=county

### `two_members_cannot_see_or_mutate_each_others_rows` (HTTP)

**Setup / resources:** Resource with owner row filter; two `member` users each with own rows.

**Requests / steps:**

- POST /v1/{resource} as A and B
- GET/PATCH/PUT/DELETE B's id as A → 404/403 (isolation)

### `owner_cannot_put_or_patch_ownership_out_of_scope` (HTTP)

**Setup / resources:** Owner-scoped resource.

**Requests / steps:**

- PATCH/PUT attempting to change owner field out of scope → rejected; row unchanged

### `admin_since_does_not_bypass_owner_row_filters` (HTTP)

**Setup / resources:** Owner-scoped resource; user with `admin_since` set.

**Requests / steps:**

- Admin flag must not bypass data-plane owner filters on /v1

### `permission_matrix` (HTTP)

**Setup / resources:** Widgets resources with selective read/update/delete grants; `register_owner_scoped_resource` style seeding.

**Requests / steps:**

- GET /v1/widgets_read_ok → 200
- GET /v1/widgets_no_perms → 403
- PATCH /v1/widgets_update_ok/{id} → 200; widgets_no_update → 403
- DELETE /v1/widgets_delete_ok/{id} → 200; widgets_no_delete → 403
- Wrong action grant → 403

### `put_preserves_unwritable_fields` (HTTP)

**Setup / resources:** Resource with field-restricted update permission.

**Requests / steps:**

- PUT /v1/{resource}/{id} omitting or clearing non-writable fields — those fields must remain
- GET to verify

### `read_only_rejects_writes_even_when_permissions_exist` (HTTP)

**Setup / resources:** `readOnly: true` resource with write permissions still present.

**Requests / steps:**

- POST/PATCH/PUT/DELETE → 403
- GET list/show → 200

### `service_account_key_lifecycle` (HTTP)

**Setup / resources:** Homes; service account + key via admin DB helpers; owner-scoped notes resource.

**Requests / steps:**

- GET /api/auth/whoami — service Bearer
- GET /v1/properties — allowed for account role
- GET/DELETE /v1/notes_scoped_a[/{id}] — scope enforced
- Ban or delete account → subsequent calls 401

### `import_batch_dispatch_and_worker_processing` (Mixed)

**Setup / resources:** Private Postgres (worker needs committed data); homes; agent session; worker process draining `import` jobs.

**Requests / steps:**

- POST /v1/properties/import — CSV/body batch
- Worker claims job and inserts rows
- GET /v1/properties — rows present

_Requires a private DB + background worker, not a rolled-back test transaction._

### `import_validation_and_permission_denial` (HTTP)

**Setup / resources:** Homes transactional; user without import permission.

**Requests / steps:**

- POST /v1/properties/import — invalid rows → validation errors
- POST /v1/favorites/import — denied role → 403

### `import_requires_explicit_user_id_with_no_token_claim_injection` (HTTP)

**Setup / resources:** Homes; import body that might try to inject user/owner from a token claim.

**Requests / steps:**

- POST /v1/…/import — owner/user fields must be explicit; token claims must not silently inject

## Row filter parity

Each test registers a scoped resource, seeds rows, and compares list vs show (and write paths). Replace `{resource}` with the seeded name.

### `gte_on_a_number_field_does_not_match_a_smaller_value_in_either_path` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Scoped number `gte`; index vs show agree.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Scoped number `gte`; index vs show agree._

### `eq_on_a_number_field_does_not_match_a_string_of_the_same_digits` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Type-strict eq.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Type-strict eq._

### `neq_hides_a_row_whose_scoped_field_is_absent_in_both_paths` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: neq + absent key.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_neq + absent key._

### `nin_hides_a_row_whose_scoped_field_is_absent_in_both_paths` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: nin + absent key.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_nin + absent key._

### `is_null_matches_both_an_absent_key_and_a_json_null` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: is_null.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_is_null._

### `is_not_null_matches_only_a_present_non_null_value` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: is_not_null.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_is_not_null._

### `the_remaining_operators_agree_between_index_and_show` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Remaining ops parity.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Remaining ops parity._

### `a_claim_scoped_filter_shows_only_the_callers_own_rows_in_both_paths` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Claim/owner filter.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Claim/owner filter._

### `a_filter_on_a_field_the_resource_does_not_have_matches_nothing` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Unknown field filter.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Unknown field filter._

### `create_is_rejected_when_the_new_row_would_be_outside_the_callers_scope` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: POST out of scope.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_POST out of scope._

### `patching_a_scoped_field_out_of_scope_is_rejected_and_leaves_the_row_unchanged` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: PATCH out of scope.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_PATCH out of scope._

### `import_is_rejected_when_rows_would_land_outside_the_callers_scope` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: POST …/import out of scope.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_POST …/import out of scope._

### `an_authenticated_user_with_no_role_gets_403_not_the_anonymous_grant` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: No role ≠ anonymous.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_No role ≠ anonymous._

### `include_sideload_hides_a_target_row_the_role_cannot_read` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Homes include listed_by.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Homes include listed_by._

### `datetime_row_scopes_compare_as_timestamps_in_both_paths` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Datetime scopes.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Datetime scopes._

### `a_datetime_row_scope_skips_values_it_cannot_read_instead_of_failing` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Junk datetime values.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Junk datetime values._

### `a_permission_with_an_unreadable_timestamp_literal_matches_nothing_instead_of_failing` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Bad literal in permission.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Bad literal in permission._

### `public_datetime_filters_compare_as_timestamps_and_reject_unreadable_values` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: Query string datetime filters.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_Query string datetime filters._

### `a_large_import_is_rejected_by_row_number_without_a_round_trip_each` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: POST /v1/owned_bulk/import oversized.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_POST /v1/owned_bulk/import oversized._

### `a_list_filter_value_of_the_wrong_type_is_a_400_not_a_500` (HTTP)

**Setup / resources:** spawn + register_scoped_resource / seed_row; some use homes.

**Requests / steps:**

- Exercise filter/write path: GET typed_lists?level__in=… wrong types → 400.
- GET /v1/{resource} and GET /v1/{resource}/{id}
- POST/PATCH/PUT/DELETE or POST …/import as applicable

_GET typed_lists?level__in=… wrong types → 400._

## Control plane `/registry`

Admin Bearer. Flat JSON bodies.

### `metadata_full_crud_lifecycles` (HTTP)

**Setup / resources:** Homes; admin_client Bearer.

**Requests / steps:**

- CRUD /registry/resources
- CRUD /registry/fields
- Attach/detach /registry/resources/{name}/fields[/{field}]
- CRUD /registry/permissions
- CRUD /registry/webhooks

### `metadata_admin_gate` (HTTP)

**Setup / resources:** Plain spawn; user session cookie vs admin Bearer.

**Requests / steps:**

- User cookie on /registry/* → 401
- Admin Bearer → 200

### `control_plane_gate_behaviors` (HTTP)

**Setup / resources:** seed_admin / set_admin / set_role / ban; cookie and Bearer.

**Requests / steps:**

- GET /registry/resources — cookie without admin_since → 401
- Role column `admin` without admin_since → 401
- Banned admin → 401
- Valid admin Bearer → 200
- Also /api/auth/whoami and /api/auth/api-key gate interactions

### `metadata_cache_invalidation` (HTTP)

**Setup / resources:** Homes; agent cookie + admin Bearer.

**Requests / steps:**

- Grant/revoke /registry/permissions — immediate effect on GET /v1/properties
- Attach field; disable/delete resource — /v1 reflects without restart

### `resource_field_binding_lifecycle` (HTTP)

**Setup / resources:** Admin creates fields; attach to articles/notes; agent uses /v1.

**Requests / steps:**

- POST /registry/fields
- POST /registry/resources/{articles|notes}/fields…
- POST /registry/permissions
- POST/GET /v1/articles and /v1/notes

### `a_max_attempts_above_the_cap_is_rejected_at_configuration_time` (HTTP)

**Setup / resources:** Admin Bearer.

**Requests / steps:**

- POST /registry/webhooks — retryConfig.maxAttempts above cap → 422

### `a_max_attempts_at_the_cap_is_accepted` (HTTP)

**Setup / resources:** Admin Bearer.

**Requests / steps:**

- POST /registry/webhooks — maxAttempts at cap → 201/200

### `the_config_and_http_validators_share_one_attempt_cap` (Non-HTTP)

**Setup / resources:** In-process comparison of the config validator vs HTTP validator constants.

**Procedure:**

- No HTTP — assert both validators share the same max-attempts constant.

### `webhook_dispatch_matching_rules` (Mixed)

**Setup / resources:** Homes; admin creates webhooks; inspect `metadata_queue_jobs` (no delivery worker required).

**Requests / steps:**

- POST /registry/webhooks — event patterns
- POST /v1/properties — enqueue `webhooks.deliver` jobs for matching patterns only

### `ledger_api_surface` (Mixed)

**Setup / resources:** Admin Bearer; seed ledger rows in-process (or via whatever write path exists).

**Requests / steps:**

- GET /healthz — 200 no auth
- GET /readyz — 200 no auth
- GET /registry/ledger
- GET /registry/ledger?action=&subject_id=&_limit=&_offset=
- GET /registry/ledger/{id}

## Docs, OpenAPI, CORS, errors

### `docs_and_openapi_enabled` (HTTP)

**Setup / resources:** Homes; openapi/docs/llms enabled (default).

**Requests / steps:**

- GET /docs → HTML
- GET /docs/properties
- POST /docs/prepare — try-it prep
- GET /docs/assets/try.js
- GET /llms.txt and /llms-full.txt
- GET /openapi.json and /openapi.yaml
- Auth for try-it: sign-up + token as needed

### `cors_reflects_only_a_trusted_origin` (HTTP)

**Setup / resources:** AuthConfig trusted origins list.

**Requests / steps:**

- OPTIONS / CORS preflight — trusted Origin reflected
- Untrusted Origin — not reflected

### `docs_and_openapi_disabled` (HTTP)

**Setup / resources:** Spawn with openapi/docs/llms flags false.

**Requests / steps:**

- GET /docs, /openapi.json, /llms.txt → 404

### `openapi_spec_matches_live_handlers` (HTTP)

**Setup / resources:** Homes; agent + admin.

**Requests / steps:**

- GET /openapi.json — paths/methods match live GET/POST/PATCH/PUT/DELETE on /v1/properties
- GET /openapi.json?registry=true — registry security schemes match /registry/resources

### `every_code_is_covered_or_documented_unreachable` (Non-HTTP)

**Setup / resources:** Static audit of error code enum vs documented unreachable set.

**Procedure:**

- No HTTP — compile-time/list coverage of error codes.

### `data_plane_error_contract` (HTTP)

**Setup / resources:** Homes + scoped resources; cookie sessions.

**Requests / steps:**

- Matrix of /v1 failures asserting `errors[].code` (unknown resource, validation, filter type, include ghost, import, …)

### `data_plane_constraint_error_contract` (HTTP)

**Setup / resources:** Resources that trigger DB constraints.

**Requests / steps:**

- POST/PATCH that violate unique/check constraints → stable JSON:API codes

### `auth_plane_error_contract` (HTTP)

**Setup / resources:** Sign-in / token / whoami / ban.

**Requests / steps:**

- Assert auth error codes for bad credentials, banned, missing session

### `registry_plane_error_contract` (HTTP)

**Setup / resources:** Admin + invalid registry payloads.

**Requests / steps:**

- POST/PATCH/DELETE /registry/* → codes for validation, not-found, auth

## MCP

Streamable HTTP at `/mcp` (MCP client, not plain REST).

### `mcp_read_tools_enforce_the_configured_role_permission` (HTTP)

**Setup / resources:** SpawnOptions.mcp_role set; owner-scoped resource; admin JWT for MCP; compare with GET /v1.

**Requests / steps:**

- POST /mcp — initialize + tools/call list_records / get_record as configured role
- GET /v1/{resource} — same visibility

### `mcp_tool_surface` (HTTP)

**Setup / resources:** MCP enabled; admin Bearer JWT; fields attached.

**Requests / steps:**

- POST /mcp — list tools; call schema tools, grant_permission, record tools

### `strict_mode_rejects_a_legacy_client` (HTTP)

**Setup / resources:** SpawnOptions.mcp_strict = true.

**Requests / steps:**

- POST /mcp — legacy/non-strict client handshake → rejected

### `v1_mcp_tool_call_with_crt_key_succeeds_authorization` (HTTP)

**Setup / resources:** Resource MCP mounted at `/v1/mcp`; user + `crt_…` key; `widgets` with `user` read; `AuthConfig.base_url` set to a public host.

**Requests / steps:**

- POST /v1/mcp — initialize + tools/call `get_record` with `Authorization: Bearer crt_…` and `Host` matching `base_url` → authorized result (not "authenticated API principal")

### `v1_mcp_rejects_disallowed_host` (HTTP)

**Setup / resources:** Same mount; `base_url` host allowlist.

**Requests / steps:**

- POST /v1/mcp with a `Host` outside the allowlist → 403

## Console (pro feature)

HTML console at `/console`. Required `--features pro` in the old suite.

### `sign_in_sets_the_session_cookie` (HTTP)

**Setup / resources:** User exists.

**Requests / steps:**

- POST /console/sign-in — sets same session cookie as API

### `a_reader_sees_rows_and_cannot_create` (HTTP)

**Setup / resources:** Homes; non-operator session; seeded properties.

**Requests / steps:**

- GET /console/resources/properties — rows visible
- POST create → forbidden

### `row_filters_still_apply` (HTTP)

**Setup / resources:** Owner-filtered data; reader session.

**Requests / steps:**

- Console list/show honor row filters

### `a_non_operator_gets_no_permissions_page` (HTTP)

**Setup / resources:** Non-admin session.

**Requests / steps:**

- GET /console/access/permissions → not available / redirect / 403

### `an_operator_can_create_a_permission` (HTTP)

**Setup / resources:** set_admin operator session.

**Requests / steps:**

- POST /console/access/permissions — create permission

### `disabling_the_console_returns_not_found` (HTTP)

**Setup / resources:** console_enabled false.

**Requests / steps:**

- GET /console → 404

### `an_operator_sees_the_getting_started_steps` (HTTP)

**Setup / resources:** Operator; empty-ish registry.

**Requests / steps:**

- GET /console — getting-started steps present

### `a_reader_overview_omits_the_operator_steps` (HTTP)

**Setup / resources:** Reader session.

**Requests / steps:**

- GET /console — no operator onboarding steps

### `a_reader_sees_the_resource_list_without_schema_editing` (HTTP)

**Setup / resources:** Reader.

**Requests / steps:**

- GET /console/resources — list without schema edit controls

### `an_operator_can_define_a_resource_and_open_its_records` (HTTP)

**Setup / resources:** Operator.

**Requests / steps:**

- POST /console/registry/new (or equivalent)
- GET /console/resources/{name}

### `a_non_operator_cannot_post_a_schema_change` (HTTP)

**Setup / resources:** Reader.

**Requests / steps:**

- POST schema change → rejected

### `the_sidebar_lists_the_snaapi_groups` (HTTP)

**Setup / resources:** Any session that can open console.

**Requests / steps:**

- GET /console — sidebar groups present

### `an_operator_sees_accounts_and_a_reader_does_not` (HTTP)

**Setup / resources:** Operator vs reader.

**Requests / steps:**

- GET /console/access/users — operator OK; reader denied

## SQLite dual-backend and Tower

### `migrate_schema_crud_queue_and_complete_query` (Non-HTTP)

**Setup / resources:** In-memory SQLite via migrate.

**Procedure:**

- Migrate; create resource + DDL; insert/list/count/filter/sort/scope/update/soft-delete; queue enqueue/claim

### `auth_signup_stack_on_sqlite` (Non-HTTP)

**Setup / resources:** SQLite pool.

**Procedure:**

- Users / accounts / sessions / API keys CRUD at the DB layer (auth stack portability)

### `import_homes_registry_loads_resource_graph_on_sqlite` (Non-HTTP)

**Setup / resources:** SQLite + examples/homes.toml.

**Procedure:**

- Import registry; assert properties fields + permissions graph

### `http_homes_registry_list_filter_sort_on_sqlite` (HTTP)

**Setup / resources:** File-backed SQLite HTTP server; homes imported; agent session.

**Requests / steps:**

- GET /v1/properties — anon → 401
- GET /v1/properties?price__gte=…&status__eq=active&_sort=price&_limit=10
- GET /v1/properties?address__contains=main&_sort=title
- GET /v1/properties/{id}

### `http_owner_filter_hides_foreign_id_on_sqlite` (HTTP)

**Setup / resources:** SQLite HTTP; owner-scoped `owned_notes_sqlite`.

**Requests / steps:**

- GET /v1/owned_notes_sqlite — foreign ids hidden
- GET/DELETE /v1/owned_notes_sqlite/{foreign} → 404
- Own id visible/deletable

### `role_scoped_bearer_list_and_show_on_sqlite` (Non-HTTP)

**Setup / resources:** In-process Tower `ServiceExt` against SQLite router (no TCP).

**Procedure:**

- Bearer list/show with role scope — same assertions as HTTP
- Prefer PASETO Bearer (from exchange/refresh); opaque `crt_` remains accepted

### `role_scoped_bearer_list_and_show_on_postgres` (Non-HTTP)

**Setup / resources:** In-process Tower against Postgres router.

**Procedure:**

- Same as SQLite Tower variant

### `http_router_serves_v1_bearer_reads_and_writes` (HTTP)

**Setup / resources:** HTTP TestApp; resource + field; Bearer (PASETO or `crt_`).

**Requests / steps:**

- GET/POST /v1/{name}
- GET /v1/{name}/{id}

### `http_router_v1_missing_resource_is_not_found` (HTTP)

**Setup / resources:** HTTP TestApp.

**Requests / steps:**

- GET /v1/definitely_missing_resource_zz → 404

## Non-HTTP: schema, registry libraries, ledger, queue, telemetry, CLI

These scenarios never (or barely) used the HTTP app. Reproduce with library calls, SQL, workers, or the `charter` CLI.

### `an_import_spans_every_registry_table_it_writes` (Non-HTTP)

**Setup / resources:** Postgres pool + otel test Recorder; homes or an equivalent TOML config.

**Procedure:**

- Store::import — assert spans for every registry table written

### `an_export_spans_every_registry_table_it_reads` (Non-HTTP)

**Setup / resources:** Same.

**Procedure:**

- Store::export — assert read spans

### `a_store_without_a_handle_records_nothing` (Non-HTTP)

**Setup / resources:** Store without telemetry handle.

**Procedure:**

- Import/export — recorder stays empty

### `append_and_idempotency` (Non-HTTP)

**Setup / resources:** raw_postgres; PostgresLedger.

**Procedure:**

- Ledger::append; duplicate idempotency key does not double-insert

### `permissions_repository_contract` (Non-HTTP)

**Setup / resources:** raw_postgres; kernel::registry::Permissions.

**Procedure:**

- Permissions CRUD repository contract

### `resource_table_provisioning_lifecycle` (Non-HTTP)

**Setup / resources:** raw_postgres; Resources API.

**Procedure:**

- Create resource → physical table + GIN/indexes; delete drops table

### `resource_field_index_provisioning_lifecycle` (Non-HTTP)

**Setup / resources:** raw_postgres.

**Procedure:**

- Attach/detach fields; indexes created/dropped with bindings

### `a_failed_table_create_leaves_no_registry_row` (Non-HTTP)

**Setup / resources:** raw_postgres; force DDL failure.

**Procedure:**

- Failed create is atomic — no orphan registry row

### `a_new_resource_table_comes_with_its_standard_indexes` (Non-HTTP)

**Setup / resources:** raw_postgres.

**Procedure:**

- New resource table has standard indexes

### `deleting_a_resource_and_its_table_is_all_or_nothing` (Non-HTTP)

**Setup / resources:** raw_postgres; inject delete failure.

**Procedure:**

- Partial delete does not leave split brain

### `recreating_a_deleted_resource_starts_with_an_empty_table` (Non-HTTP)

**Setup / resources:** raw_postgres.

**Procedure:**

- Recreate after delete → empty data table

### `a_resource_named_like_a_metadata_table_is_refused_on_delete_too` (Non-HTTP)

**Setup / resources:** raw_postgres.

**Procedure:**

- Names colliding with metadata tables refused

### `migrate_creates_a_usable_schema_and_is_idempotent` (Non-HTTP)

**Setup / resources:** Empty Postgres database.

**Procedure:**

- migrate twice; schema usable

### `migrate_adopts_a_database_created_before_migrations_existed` (Non-HTTP)

**Setup / resources:** Legacy pre-migration schema fixture.

**Procedure:**

- migrate adopts without wipe

### `reset_schema_rebuilds_the_schema_and_drops_its_data` (Non-HTTP)

**Setup / resources:** Migrated DB with data.

**Procedure:**

- reset_schema — metadata rebuilt; data cleared per rules

### `reset_schema_clears_tables_charter_no_longer_creates` (Non-HTTP)

**Setup / resources:** DB with obsolete tables.

**Procedure:**

- reset removes obsolete charter tables

### `reset_schema_keeps_resource_data_tables` (Non-HTTP)

**Setup / resources:** DB with resource data tables.

**Procedure:**

- reset keeps resource data tables

### `migration_status_reports_everything_pending_on_an_empty_database` (Non-HTTP)

**Setup / resources:** Empty DB.

**Procedure:**

- migration_status — all pending

### `migration_status_is_current_once_migrate_has_run` (Non-HTTP)

**Setup / resources:** After migrate.

**Procedure:**

- migration_status — current

### `migration_status_reports_a_partially_applied_database` (Non-HTTP)

**Setup / resources:** Partially applied migrations.

**Procedure:**

- migration_status — partial

### `migration_status_surfaces_a_migration_that_failed_partway` (Non-HTTP)

**Setup / resources:** Failed migration marker.

**Procedure:**

- migration_status — failed

### `queue_dispatch_retry_and_concurrency` (Non-HTTP)

**Setup / resources:** private_postgres; PostgresQueue + Worker.

**Procedure:**

- Dispatch; retry; concurrency lock — job never runs twice at once

### `batch_dispatch_and_cancellation` (Non-HTTP)

**Setup / resources:** private_postgres.

**Procedure:**

- dispatch_batch; cancel; finalize

### `inferred_config_creates_the_resource_and_staged_rows_land_in_its_table` (Non-HTTP)

**Setup / resources:** private_postgres; CSV infer → stage → ImportBatchJob worker.

**Procedure:**

- Spreadsheet/CSV import pipeline without HTTP

### `the_shared_allow_list_runs_every_first_party_job` (Mixed)

**Setup / resources:** private_postgres; wiremock for outbound webhook; env `CHARTER_WEBHOOK_ALLOW_INTERNAL_TARGETS` as needed.

**Requests / steps:**

- Register/run every first-party job type on the allow-list
- Outbound HTTP only to the mock webhook

### `dropping_the_guard_rolls_back_the_test_transaction` (Non-HTTP)

**Setup / resources:** Shared transactional Postgres guard.

**Procedure:**

- Write inside guard; drop guard; assert rollback — harness meta-test

### `serve_refuses_to_start_on_a_public_bind_without_a_signing_key_when_app_env_is_unset` (Non-HTTP)

**Setup / resources:** `charter` binary; `CHARTER_ENV_FILE=/dev/null`; public bind; no signing key.

**Procedure:**

- charter serve — exits/refuses

### `a_test_environment_on_a_public_bind_still_needs_a_signing_key` (Non-HTTP)

**Setup / resources:** APP_ENV=test; public bind; no key.

**Procedure:**

- charter serve — refuses

### `dev_refuses_a_public_bind_without_a_signing_key` (Non-HTTP)

**Setup / resources:** Public bind; no key.

**Procedure:**

- charter dev — refuses

### `dev_starts_on_a_public_bind_once_a_signing_key_is_set` (Mixed)

**Setup / resources:** Signing key set; public bind; private postgres optional.

**Requests / steps:**

- charter dev — starts; GET /healthz → 200

### `dev_starts_on_loopback_without_a_signing_key` (Mixed)

**Setup / resources:** Loopback bind.

**Requests / steps:**

- charter dev — starts without signing key

### `serve_starts_on_a_public_bind_with_a_signing_key_and_sets_hsts` (Mixed)

**Setup / resources:** Signing key; public bind.

**Requests / steps:**

- charter serve — HSTS header on responses

### `a_public_bind_sets_hsts_even_when_app_env_says_development` (Mixed)

**Setup / resources:** APP_ENV=development; public bind + key.

**Requests / steps:**

- HSTS still set

### `a_panicking_handler_returns_500_and_the_server_keeps_serving` (Mixed)

**Setup / resources:** Test route that panics (old harness injected `/boom`).

**Requests / steps:**

- GET /boom → 500
- GET /healthz still → 200

### `health_without_database_url_reports_the_sqlite_default` (Mixed)

**Setup / resources:** Unset DATABASE_URL.

**Requests / steps:**

- charter health — reports sqlite default path

### `migrate_without_database_url_creates_the_sqlite_default` (Non-HTTP)

**Setup / resources:** Unset DATABASE_URL; temp cwd.

**Procedure:**

- charter migrate — creates sqlite:./charter.db (or configured default)

## Index by former source file

| File | Tests |
| --- | --- |
| `api_key_flow.rs` | `api_key_flow` |
| `auth_banned.rs` | `users_banned_is_enforced` |
| `auth_middleware.rs` | `auth_middleware_rejection_paths`, `invalid_credentials_do_not_become_anonymous` |
| `auth_sign_in.rs` | `sign_in_email_lifecycle` |
| `auth_sign_out.rs` | `sign_out_lifecycle` |
| `auth_sign_up.rs` | `sign_up_email_lifecycle` |
| `change_password.rs` | `change_password` |
| `config_telemetry.rs` | `an_import_spans_every_registry_table_it_writes`, `an_export_spans_every_registry_table_it_reads`, `a_store_without_a_handle_records_nothing` |
| `console.rs` | 13 console scenarios (pro) |
| `error_contract.rs` | 5 error-contract scenarios |
| `get_session.rs` | `get_session_lifecycle` |
| `homes_registry.rs` | 8 homes `/v1` scenarios |
| `http_surfaces.rs` | docs/OpenAPI/CORS |
| `import_endpoint.rs` | 3 import scenarios |
| `include.rs` | 3 include scenarios |
| `ledger.rs` | `append_and_idempotency` |
| `ledger_api.rs` | `ledger_api_surface` |
| `mcp_tools.rs` | 3 MCP scenarios |
| `metadata_auth.rs` | `control_plane_gate_behaviors` |
| `metadata_cache.rs` | `metadata_cache_invalidation` |
| `metadata_registry.rs` | `metadata_full_crud_lifecycles`, `metadata_admin_gate` |
| `oauth_flow.rs` | 5 OAuth scenarios |
| `openapi_conformance.rs` | `openapi_spec_matches_live_handlers` |
| `owner_isolation.rs` | 3 owner-isolation scenarios |
| `permissions_enforcement.rs` | `permission_matrix` |
| `permissions_registry.rs` | `permissions_repository_contract` |
| `put_field_acl.rs` | `put_preserves_unwritable_fields` |
| `queue.rs` | `queue_dispatch_retry_and_concurrency` |
| `queue_batch.rs` | `batch_dispatch_and_cancellation` |
| `read_only_enforcement.rs` | `read_only_rejects_writes_even_when_permissions_exist` |
| `resource_ddl_atomicity.rs` | 5 DDL atomicity scenarios |
| `resource_fields_provisioning.rs` | `resource_field_index_provisioning_lifecycle` |
| `resource_fields_registry.rs` | `resource_field_binding_lifecycle` |
| `resources_provisioning.rs` | `resource_table_provisioning_lifecycle` |
| `row_filter_parity.rs` | 20 row-filter scenarios |
| `schema_lifecycle.rs` | 9 migrate/reset/status scenarios |
| `service_account_keys.rs` | `service_account_key_lifecycle` |
| `spreadsheet_import.rs` | `inferred_config_creates_the_resource_and_staged_rows_land_in_its_table` |
| `sqlite_smoke.rs` | 5 SQLite smoke scenarios |
| `startup_policy.rs` | 10 CLI/startup scenarios |
| `token_exchange.rs` | `token_exchange` |
| `access_token_flow.rs` | `access_token_http_flow`, `access_token_runtime_honors_token_version` |
| `transaction_rollback.rs` | `dropping_the_guard_rolls_back_the_test_transaction` |
| `v1_tower.rs` | 4 Tower/HTTP router scenarios |
| `webhook_dispatch.rs` | `webhook_dispatch_matching_rules` |
| `webhook_retry_cap.rs` | 3 webhook retry-cap scenarios |
| `worker_registration.rs` | `the_shared_allow_list_runs_every_first_party_job` |

## What stayed in the repo

- Unit tests in `#[cfg(test)]` modules inside crates
- `crates/server/tests/` (telemetry against private `AppState`)
- `crates/otel/tests/` (library telemetry / propagation)

