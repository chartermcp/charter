# Charter example apps

Three static pages. Auth and records go only through Charter. There is no build step and no app server of their own.

| App | Config | Page |
| --- | --- | --- |
| Chat | `examples/chat/charter.toml` | `examples/chat/index.html` |
| Shared todos | `examples/todos/charter.toml` | `examples/todos/index.html` |
| Map pins | `examples/map/charter.toml` | `examples/map/index.html` |

Each file is one database. Chat and todos both define a resource named `memberships` (channel members versus list members). Importing the second file into the first database rewrites that resource. Field definitions are global as well.

## Run one app

Point `DATABASE_URL` at an empty Postgres database, then:

```sh
charter migrate
charter import config --path examples/chat/charter.toml --apply

CHARTER_HOST=127.0.0.1 \
CHARTER_TRUSTED_ORIGINS=http://127.0.0.1:8080 \
charter serve
```

`charter serve` with the default bind (`0.0.0.0`) refuses to start on the built-in development cookie key. `--host 127.0.0.1` is the local HTTP setup: the session cookie is `HttpOnly; SameSite=Lax` and is not marked `Secure`.

Serve the pages from this directory so the browser origin matches `CHARTER_TRUSTED_ORIGINS`:

```sh
cd examples
python3 -m http.server 8080 --bind 127.0.0.1
```

Open:

- http://127.0.0.1:8080/chat/ against the chat database
- http://127.0.0.1:8080/todos/ against the todos database
- http://127.0.0.1:8080/map/ against the map database

The API field on each page defaults to `http://127.0.0.1:3000`. Run a second and third `charter serve` on other ports if you want all three databases at once, and point the field at that port. Opening the HTML file from disk does not work: `file://` is not a trusted origin, so the browser drops the cross-origin cookie.

Sign-up uses role `user` unless `CHARTER_DEFAULT_ROLE` is set. The configs grant that role. Passwords must be at least 12 characters (`PASSWORD_MIN_LENGTH`).

Todos and map are the same commands with `examples/todos/charter.toml` and `examples/map/charter.toml`.

To replace a database with a different example:

```sh
charter import config --path examples/todos/charter.toml --apply --prune --yes
```

`--prune --yes` drops every resource the file does not name, and the rows in those tables. A process that is already running answers a pruned resource with 404, detail `resource <name> does not exist`, and clears its resource cache instead of returning 500 `failed to list records`. Restart `charter serve` so new resources from the file are routed.

## What the pages do

Every page signs up and signs in with `POST /api/auth/sign-up/email` and `POST /api/auth/sign-in/email`, reads `GET /api/auth/whoami`, signs out with `POST /api/auth/sign-out`, and changes the password with `POST /api/auth/change-password`. Requests use `fetch` with `credentials: "include"` so the `charter_auth_session_token` cookie is sent. Record writes are JSON:API (`Content-Type: application/vnd.api+json`).

Profile shows the whoami name, email, role, and id. Name changes use `PATCH /api/auth/whoami`; account deletion uses `DELETE /api/auth/me` with `currentPassword`. The example pages still treat those as display-only and keep a separate “Delete my data” action that only removes app rows.

Chat creates a channel, then a membership for the creator. Messages for the selected channel come from `GET /v1/messages?channel_id__eq=…&_sort=created_at` with `Accept: text/event-stream`. A small fetch wrapper parses the stream (native `EventSource` is not used). Other channels are listed too, because the server returns every channel.

Todos creates a list with `owner_id` set from whoami. Items are loaded with `list_id__eq`. An invite stores an email and a list id. The invitee is asked to sign up with that email. The page then compares `invites.email` to the whoami email and, on Accept, `POST`s a membership. The server does not do that comparison.

Map draws pins with Leaflet from the unpkg CDN. Adding a pin `POST`s `/v1/pins`. `GET /v1/pins` with `Accept: text/event-stream` reloads the markers when a pin is created. Update and delete are offered only for the caller’s pins.

## Pain points

These are requests made against Charter 1.0.0-alpha.6 while the pages were built. Config snippets are the ones that produced the response.

### Name and account deletion over HTTP

`PATCH /api/auth/whoami` with `{"name":"Augusta"}` updates the display name only (not email or role) and returns the whoami body. It accepts the same credentials as `GET /api/auth/whoami` (session cookie, API key, or access token) and writes `user.updated` to the ledger.

`DELETE /api/auth/me` with `{"currentPassword":"…"}` deletes the signed-in user after a throttled password re-check. Sessions, API keys, credential accounts, and organization memberships cascade with the user. `/v1` rows the user owns stay until a separate “Delete my data” (or similar) pass soft-deletes them; relation dependents of those rows follow `relations.onDelete` (see the Resources docs). Success clears auth cookies and writes `user.deleted`.

While these pages were built against 1.0.0-alpha.6, those routes were missing (`PATCH /api/auth/whoami` → 405; `DELETE /api/auth/me` → 404).

### A filter cannot say “a channel I belong to”

Permission filters are an AND of comparisons on the row being read. `--apply` accepts only `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `in`, `nin`, `is_null`, `is_not_null`. The only claim that resolves is `id`.

A dry run of this filter exits 0 and lists the permission as a normal create:

```toml
[[permissions]]
resourceName = "messages"
role = "user"
action = "read"
fields = ["channel_id"]
filters = [{ operator = "exists", field = "channel_id" }]
```

`--apply` rejects it:

```text
error[registry.invalid]: invalid permission
  messages user read
  filters[0].operator: `exists` is not supported; must be one of: eq, neq, gt, gte, lt, lte, in, nin, is_null, is_not_null (invalid_value)
```

`operator = "like"` fails the same way. The fixture comment in `crates/database/tests/fixtures/config.toml` still lists `exists`, `like`, and `refTable`. Those are not enforced.

This filter does import. `refTable` is stored on the permission row and ignored. `in` plus `claim = "id"` becomes `channel_id IN (the caller’s user id)`:

```toml
filters = [{ field = "channel_id", operator = "in", refTable = { table = "memberships", field = "channel_id" }, claim = "id" }]
```

`POST /v1/messages` returned 201. `GET /v1/messages` returned `{"data":[],"meta":{"total":0}}` while the messages table still had 1 row.

Two `[[permissions]]` entries with the same resource, role, and action do not OR. Importing a second `notes` / `user` / `read` row reported `1 updated` and left a single permission, the later one. There is no way to say “owner or member” as two grants.

Workaround in the chat config: `messages` and `channels` reads for role `user` have no row filter. Membership reads and deletes are filtered with `user_id` `eq` `claim` `id`, which does work. The page loads `GET /v1/memberships` and only subscribes to those channel ids.

That is not enforcement. With Ada in the channel and Grace not:

- `GET /v1/messages?channel_id__eq=<channel>` as Grace returned 200 and Ada’s message.
- `POST /v1/messages` as Grace, body `intruder`, returned 201. `author_id` was Grace, not the UUID she sent.
- `GET /v1/channels` as Grace returned both channels (`total` 2).
- Ada `DELETE /v1/messages/<grace’s message>` returned 404 `record not found`, not 403. The delete filter is `author_id` `eq` `claim` `id`, and a row outside it is hidden.

Todos has the same hole. A user who was not invited:

- `GET /v1/lists` returned the owner’s “Groceries” list.
- `GET /v1/items?list_id__eq=<list>` returned “Milk”.
- `PATCH /v1/items/<id>` with `{"done":true}` returned 200. Item update has no row filter, because membership cannot be expressed. The update permission’s `fields` are only `title` and `done`, so the response dropped `list_id` and `author_id`.
- `POST /v1/memberships` with that `list_id` returned 201. No invite was required.
- The owner’s `DELETE` of that membership returned 404 `record not found`. Delete is filtered to `user_id` `eq` `claim` `id`, so the owner cannot remove someone else.

The page only requests lists the caller owns (`owner_id__eq`) or has a membership for. That is a client filter.

### Invites cannot be matched to the signed-in user

`claim` is only `id`. A check or filter of `claim = "email"` imports, then fails closed.

Scratch config:

```toml
checks = [{ field = "author_id", operator = "eq", claim = "email" }]
filters = [{ field = "author_id", operator = "eq", claim = "email" }]
```

`POST /v1/messages` with the caller’s id in `author_id` returned 422 `forbidden_value`, detail `cannot be set for this identity`, pointer `/data/attributes/author_id`.

After inserting a messages row in SQL, `GET /v1/messages` returned `total` 0 and no error. The table had 1 row. An unknown claim looks like an empty collection.

`/v1` cannot look up `metadata_users` by email. The todos page stores `invites.email` plus `list_id`, asks the invitee to sign up with that address, and compares the address to whoami in the browser. Accept is `POST /v1/memberships` with `user_id` set from whoami. User `other@example.com` was not the invited address and the create still returned 201.

The invitee cannot delete the invite. `DELETE /v1/invites/<id>` as that user returned 404 `record not found`. Delete is filtered to `inviter_id` `eq` `claim` `id`.

A bad address is rejected by the binding, not by a link to an account: `email` `not-an-email` returned 422 `pattern`, detail `must match pattern`.

### `filter[channel_id]` is not a list filter

`GET /v1/messages?filter[channel_id]=<uuid>` returned 400:

```json
{"errors":[{"status":"400","code":"invalid_query_param","title":"Bad Request","detail":"unknown query parameter \"filter[channel_id]\"","source":{"parameter":"filter[channel_id]"}}]}
```

The working form is `channel_id__eq`. With `Accept: text/event-stream` on `GET /v1/messages?channel_id__eq=<uuid>`, the stream sent `event: snapshot` and then `event: messages.created` when another request posted a message. `GET /v1/pins` did the same with `event: pins.created`. Comment lines (`: keepalive`) are ignored by the page’s parser.

### Auth users as relation targets

Charter exposes signed-up accounts as the built-in read-only resource `auth_users` (backed by `metadata_users`). You do not declare it in the config file:

```toml
[[fields]]
name = "author_id"
type = "relation"
relations = { resource = "auth_users", type = "many-to-one", name = "author" }
```

Relation checks and `?include=author` load that account. Attributes default to `name` for role `user` (seeded Read). Add `email` to the permission `fields` list to opt in. `GET /v1/auth_users` is refused; fetch by id or include only. An app may still declare its own `users` resource for profiles — that name is not reserved. The example files still use `type = "uuid"` for caller ids; switching them to `auth_users` is optional.

### Soft-delete cascade (default)

Deleting a parent now soft-deletes live many-to-one / one-to-one rows that point at it (`onDelete` omitted or `cascade`), in the same transaction, without a separate child delete permission. `GET /v1/messages?channel_id__eq=<id>` after `DELETE /v1/channels/<id>` returns `total` 0. Set `onDelete = "none"` on the child relation to keep the old orphan behavior, or `onDelete = "restrict"` to refuse the parent delete with 409 `bound` while dependents exist. Cascades that would soft-delete more than 10,000 related rows fail with 409 `conflict` and roll back. The todos page no longer needs to delete items before the list once `list_id` uses the default.

### Cookie, CORS, and a second import while serve is running

`charter serve` with no `--host` exited before listen:

```text
error[runtime.internal]: refusing to start with the built-in development cookie signing key, which is published in Charter's source: set COOKIE_SIGNING_KEY (generate one with `openssl rand -base64 64`), or bind a loopback address (--host 127.0.0.1) with APP_ENV=development if this really is a local machine
```

On `127.0.0.1` the sign-up `Set-Cookie` lines were `HttpOnly; SameSite=Lax; Path=/` with no `Secure` flag. A page on another origin needs that origin listed. `GET /api/auth/whoami` with `Origin: http://127.0.0.1:8080` returned `access-control-allow-origin: http://127.0.0.1:8080` and `access-control-allow-credentials: true`. The same call with `Origin: http://127.0.0.1:9999` did not return `access-control-allow-origin`. Preflight for `POST` and `Content-Type` from the trusted origin returned 200 and allowed `content-type` and `authorization`.

Importing `examples/todos/charter.toml --apply` into the chat database updated `memberships` (the `user_id` binding’s `uniqueWith` moved from `channel_id` to `list_id`) and added lists, items, invites, and then pins. A later dry run of the chat file reported `UPDATED: 4` for that resource. `--apply --prune --yes` of the chat file deleted 34 rows and restored the chat shape. While `charter serve` kept running, `GET /v1/lists` returned 404 `resource lists does not exist` rather than 500 `failed to list records`.

### Sign-up errors

A second `POST /api/auth/sign-up/email` for an email that already exists returns 422 `signup_failed`, detail `Unable to complete sign-up with this email. Try signing in or use a different email.`, pointer `/email`. That detail does not say the address is invalid and does not say an account exists. Malformed addresses still return 422 `invalid_email` (`must be a valid email address`). Sign-up rate-limits every attempt from an IP to 20 per 15 minutes across all addresses, and also keeps per-email failure buckets (5 per 15 minutes); either limit returns 429 with `Retry-After`. A later Pro/SMTP “check your inbox” flow may replace the taken-address response; it is not in this release.

An 11-character password returned 422 `min_length`, detail `must be at least 12 characters`, pointer `/password`. Auth bodies are flat JSON; `source.pointer` matches that shape (`/password`, `/email`, `/name`), while `/v1` JSON:API documents keep `/data/attributes/...`.

A second membership for the same user and channel returned 409 `conflict`, detail `a record with the same user_id, channel_id already exists`. That comes from `unique = true` and `uniqueWith = ["channel_id"]` on chat memberships, and the same shape with `list_id` on todo memberships.
