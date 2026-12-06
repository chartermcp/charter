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

`--prune --yes` drops every resource the file does not name, and the rows in those tables. Restart `charter serve` after that. A process that is already running keeps the old route and returns 500 `failed to list records` (`relation "lists" does not exist`) until it restarts. After a restart the same path is 404, detail `resource lists does not exist`.

## What the pages do

Every page signs up and signs in with `POST /api/auth/sign-up/email` and `POST /api/auth/sign-in/email`, reads `GET /api/auth/whoami`, signs out with `POST /api/auth/sign-out`, and changes the password with `POST /api/auth/change-password`. Requests use `fetch` with `credentials: "include"` so the `charter_auth_session_token` cookie is sent. Record writes are JSON:API (`Content-Type: application/vnd.api+json`).

Profile shows the whoami name, email, role, and id. Name and account deletion are not editable there. “Delete my data” deletes app rows the caller is allowed to delete. It does not delete the account.

Chat creates a channel, then a membership for the creator. Messages for the selected channel come from `GET /v1/messages?channel_id__eq=…&_sort=created_at` with `Accept: text/event-stream`. A small fetch wrapper parses the stream (native `EventSource` is not used). Other channels are listed too, because the server returns every channel.

Todos creates a list with `owner_id` set from whoami. Items are loaded with `list_id__eq`. An invite stores an email and a list id. The invitee is asked to sign up with that email. The page then compares `invites.email` to the whoami email and, on Accept, `POST`s a membership. The server does not do that comparison.

Map draws pins with Leaflet from the unpkg CDN. Adding a pin `POST`s `/v1/pins`. `GET /v1/pins` with `Accept: text/event-stream` reloads the markers when a pin is created. Update and delete are offered only for the caller’s pins.

## Pain points

These are requests made against Charter 1.0.0-alpha.6 while the pages were built. Config snippets are the ones that produced the response.

### No HTTP way to change your name or delete the account

Signed in with the session cookie:

| Request | Response |
| --- | --- |
| `PATCH /api/auth/whoami` body `{"name":"Augusta"}` | 405 `method_not_allowed`, detail `method not allowed` |
| `POST /api/auth/update-user` | 404 `not_found`, detail `route not found` |
| `PUT /api/auth/me` | 404 `route not found` |
| `DELETE /api/auth/me` | 404 `route not found` |
| `POST /api/auth/delete-user` | 404 `route not found` |
| `PATCH /api/auth/user` | 404 `route not found` |
| `DELETE /api/users/me` | 404 `route not found` |

`GET /api/auth/whoami` returns the name, email, role, and id. `POST /api/auth/change-password` with `currentPassword` and `newPassword` returns 200. Changing the name and deleting the user remain `charter users update` and `charter users delete`.

“Delete my data” on the pages therefore deletes resources the caller owns (`claim: "id"` on the app tables), not the `metadata_users` row.

### A claim check does not make a required field optional

Roles and permissions say an `eq` check makes the field optional and overwrites the client value. Required validation runs first.

`examples/chat/charter.toml`:

```toml
{ field = "created_by", required = true }

[[permissions]]
resourceName = "channels"
role = "user"
action = "create"
fields = ["name", "created_by"]
checks = [{ field = "created_by", operator = "eq", claim = "id" }]
```

`POST /v1/channels` with `{"data":{"type":"channels","attributes":{"name":"general"}}}` returned:

```json
{"errors":[{"status":"422","code":"required","title":"Validation Error","detail":"must not be empty","source":{"pointer":"/data/attributes/created_by"}}]}
```

The same 422 happens for `user_id` on memberships and `author_id` on messages. Sending a different UUID is accepted and then replaced. `created_by: "00000000-0000-4000-8000-000000000099"` was stored as the caller’s real id.

On a scratch resource where `author_id` was not `required`, omitting it returned 201 and the stored `author_id` was the caller. The documented “optional” behavior depends on the binding not being required. The example files keep `required = true` and the pages send the caller id so the check still has a value to overwrite.

The same pattern is on `owner_id`, `inviter_id`, and map `author_id`.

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

### Auth users are not a resource you can relate to

A relation whose target is missing fails import:

```toml
[[fields]]
name = "author_id"
type = "relation"
relations = { resource = "users", type = "many-to-one", name = "author" }
```

```text
error[registry.invalid]: invalid field
  author_id
  relations.resource: resource `users` is not declared in this file (not_found)
```

Declaring a `users` resource does not connect it to sign-up. With that resource `readOnly = true` and `author_id` checked from `claim` `id`, `POST /v1/notes` returned 422 `invalid_relation`, detail `related users row <auth user uuid> does not exist`. The client cannot create that row with the auth user’s id: a client-supplied `data.id` on `POST` is refused. The example files use `type = "uuid"` for caller ids instead.

### Deletes do not cascade

`DELETE /v1/channels/<id>` returned 204. `GET /v1/channels/<id>` then returned 404. `GET /v1/messages?channel_id__eq=<id>` still returned `total` 2. Soft-delete does not remove messages that point at the channel. The todos page deletes items with `list_id__eq` before it deletes the list. “Delete my data” cannot remove other people’s messages in a channel you created, because that delete is author-scoped and the channel delete does not cascade.

### Cookie, CORS, and a second import while serve is running

`charter serve` with no `--host` exited before listen:

```text
error[runtime.internal]: refusing to start with the built-in development cookie signing key, which is published in Charter's source: set COOKIE_SIGNING_KEY (generate one with `openssl rand -base64 64`), or bind a loopback address (--host 127.0.0.1) with APP_ENV=development if this really is a local machine
```

On `127.0.0.1` the sign-up `Set-Cookie` lines were `HttpOnly; SameSite=Lax; Path=/` with no `Secure` flag. A page on another origin needs that origin listed. `GET /api/auth/whoami` with `Origin: http://127.0.0.1:8080` returned `access-control-allow-origin: http://127.0.0.1:8080` and `access-control-allow-credentials: true`. The same call with `Origin: http://127.0.0.1:9999` did not return `access-control-allow-origin`. Preflight for `POST` and `Content-Type` from the trusted origin returned 200 and allowed `content-type` and `authorization`.

Importing `examples/todos/charter.toml --apply` into the chat database updated `memberships` (the `user_id` binding’s `uniqueWith` moved from `channel_id` to `list_id`) and added lists, items, invites, and then pins. A later dry run of the chat file reported `UPDATED: 4` for that resource. `--apply --prune --yes` of the chat file deleted 34 rows and restored the chat shape. Until `charter serve` was restarted, `GET /v1/lists` was 500 `internal_error` / `failed to list records` because the process still routed to a dropped table.

### Sign-up errors that look like something else

A second `POST /api/auth/sign-up/email` for an email that already exists returned 422 `invalid_email`, detail `must be a valid email address`, pointer `/data/attributes/email`. The account is not distinguished from a malformed address.

An 11-character password returned 422 `min_length`, detail `must be at least 12 characters`, pointer `/data/attributes/password`. The auth body is a flat JSON object, not a JSON:API document. The pointer still starts at `/data/attributes`.

A second membership for the same user and channel returned 409 `conflict`, detail `a record with the same user_id, channel_id already exists`. That comes from `unique = true` and `uniqueWith = ["channel_id"]` on chat memberships, and the same shape with `list_id` on todo memberships.
