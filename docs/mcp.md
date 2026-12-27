Operators manage the registry from a trusted local client over stdio, and authenticated users read and write records over HTTP under the same permissions as REST `/v1`.

Charter speaks the Model Context Protocol (MCP) over two transports:

- **stdio** (`mcp:stdio`): a trusted local process that offers the registry tools. It has no login, so anyone who can launch it can change the schema.
- **HTTP** (`/mcp`): an endpoint for remote clients that send a Bearer access token, the same kind of token `/v1` accepts. Each caller gets record tools for the resources their roles reach. Holders of the admin role also get the registry tools.

To connect a local operator agent, print the registration commands for your checkout and paste the one for your client:

```sh
charter mcp:instructions
```

To connect a remote agent, issue a token and point the client at `https://your-host/mcp`:

```sh
charter tokens:create ada@example.com claude
```

Without the `charter` binary on your PATH, run the same commands with `cargo run -- <command>`.

## Two transports

| | stdio | HTTP |
| --- | --- | --- |
| **Entry point** | `mcp:stdio` command | `/mcp` endpoint |
| **Auth** | None. Trust comes from being able to run the process | `Authorization: Bearer <token>` |
| **Registry tools** | Always | Only for holders of `CHARTER_ADMIN_ROLE` |
| **Record tools** | None | For the actions and resources the caller's roles are granted |
| **Acts as** | No user. Ledger entries have source `mcp` and no actor | The token's user |

> [!INFO]
> `mcp:stdio` replaces the old `mcp:serve` command. Re-register local clients that still launch `mcp:serve`.

## stdio

`mcp:stdio` serves the registry tools to one client over stdin and stdout. stdout carries the protocol, so the command writes its status to stderr.

The server reads `.env` and its config relative to the project, so the client has to start it from the project directory. `mcp:instructions` handles that for you: it wraps the current executable in `sh -c 'cd <project> && exec <charter> mcp:stdio'` and prints that command for each client:

```sh
claude mcp add charter -- sh -c 'cd /path/to/charter && exec /path/to/charter mcp:stdio'
codex mcp add charter -- sh -c 'cd /path/to/charter && exec /path/to/charter mcp:stdio'
code --add-mcp '{"name":"charter","command":"sh","args":["-c","cd /path/to/charter && exec /path/to/charter mcp:stdio"]}'
```

Claude Desktop, Cursor, Windsurf and other clients that read an `mcpServers` config (`claude_desktop_config.json`, `.cursor/mcp.json`, ...):

```json
{
  "mcpServers": {
    "charter": {
      "command": "sh",
      "args": ["-c", "cd /path/to/charter && exec /path/to/charter mcp:stdio"]
    }
  }
}
```

Run `mcp:instructions` from the binary you want clients to launch, such as a release build, because the printed paths come from the running executable and the current directory.

Pending migrations run when the process boots unless `CHARTER_AUTO_MIGRATE=false`. Creating or deleting a resource builds or drops its data table inline, so no queue worker needs to be running.

> [!WARNING]
> stdio has no user identity, so it offers no record tools. To read or write records from an agent, use HTTP with a token.

## HTTP

`/mcp` serves MCP over Streamable HTTP. Every request must carry a valid access token:

```http
POST /mcp
Authorization: Bearer <token>
Content-Type: application/json
Accept: application/json, text/event-stream
```

A missing, invalid, expired or revoked token gets `401` with `WWW-Authenticate: Bearer` and a JSON:API error body, the same as `/v1`.

The endpoint is stateless. It issues no MCP session ids and answers each JSON-RPC request with a plain JSON response. The tools are rebuilt on every request from that request's token, so no session can carry one caller's tools over to another. CORS is enabled for `/mcp`, like `/api/*`.

### Tokens

Access tokens are signed PASETO `v4.local` strings backed by a revocable row. Get one in either of these ways:

- **CLI:** `charter tokens:create <email> [name]` prints the token once. It cannot be recovered later.
- **Web UI:** sign in at `/login`, then create a token from `/account`.
- **API (password mode):** `POST /api/auth/token` with `{"email": "...", "password": "...", "name": "..."}` returns `{"access_token": "...", "token_type": "Bearer", "expires_at": "..."}`. Rate-limited to 10 requests per minute. Hidden when `CHARTER_AUTH_MODE=sso`.
- **API (SSO / web session):** after social login, `POST /api/auth/token/session` (session cookie + CSRF) issues a Bearer token.

Self-service signup is off by default (`CHARTER_ALLOW_SIGNUP=false`). When enabled in password mode, `POST /api/users` creates an account and assigns `CHARTER_DEFAULT_ROLE` when that role exists. Authenticated callers can `GET`/`PATCH /api/user` and, in password mode, `PUT /api/user/password`.

Revoke a token with `charter tokens:revoke [id]` or `DELETE /api/auth/token` (send the token itself as the Bearer credential). Revocation takes effect immediately. Tokens expire after `CHARTER_TOKEN_TTL` seconds (default 30 days).

Roles are resolved from the database when a token is checked, not when it is issued. Assigning or revoking a role, including the admin role, applies to the user's next request.

### Register a client

Claude Code:

```sh
claude mcp add --transport http charter https://your-host/mcp \
  --header "Authorization: Bearer $CHARTER_TOKEN"
```

Clients that read an `mcpServers` config with remote servers:

```json
{
  "mcpServers": {
    "charter": {
      "url": "https://your-host/mcp",
      "headers": {
        "Authorization": "Bearer <token>"
      }
    }
  }
}
```

To check a token by hand:

```sh
curl -s https://your-host/mcp \
  -H "Authorization: Bearer $CHARTER_TOKEN" \
  -H "Content-Type: application/json" \
  -H "Accept: application/json, text/event-stream" \
  -H "MCP-Protocol-Version: 2025-06-18" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'
```

## Admin and user tools

Over HTTP, the token's roles decide which tools are offered:

| Caller | Tools |
| --- | --- |
| Holds the `CHARTER_ADMIN_ROLE` role (default `admin`) | Registry tools, plus record tools for their grants |
| Any other authenticated user | Record tools for their grants only |
| A user whose roles hold no permissions | No tools |

The admin role only unlocks the registry tools. It does not grant record access: an admin whose role can only read `posts` gets `list_records` and `get_record`, but not `create_record`. To give admins record access, grant permissions to the admin role like any other role.

Calling a tool you weren't offered, such as a registry tool without the admin role, fails with the JSON-RPC error `tool not found`.

Registry writes made over HTTP are recorded in the ledger with source `mcp` and the admin as the actor.

> [!WARNING]
> Anyone who holds a role with this name can change resources, fields, roles, permissions and users through `/mcp`. Set `CHARTER_ADMIN_ROLE` to a role only operators hold.

## Record tools

Record tools are offered over HTTP only. They go through the same authorization as `/v1`: role grants, field lists, row filters, write checks and field projections all apply, and errors carry the same detail text as the API.

| Tool | Action | `/v1` equivalent |
| --- | --- | --- |
| `list_records` | read | `GET /v1/{resource}` |
| `get_record` | read | `GET /v1/{resource}/{id}` |
| `create_record` | create | `POST /v1/{resource}` |
| `update_record` | update | `PATCH /v1/{resource}/{id}` |
| `delete_record` | delete | `DELETE /v1/{resource}/{id}` |

Each tool's `resource` argument is an enum that lists only the enabled resources the caller's roles hold that action on, so the model only sees resources it can use. A tool with no resources to offer is left out. Read-only resources are never offered to `create_record`, `update_record` or `delete_record`. Naming a resource outside the enum is still refused, with the same error `/v1` gives.

The tool list depends on the caller's roles, so it is marked private and uncacheable for clients that support cache hints. Permission changes show up on the client's next `tools/list`. Each process caches the registry for up to `CHARTER_REGISTRY_TTL` seconds (default 30).

### `list_records`

| Argument | Description |
| --- | --- |
| `resource` | The resource to list |
| `filter` | Filters keyed `field__operator`, such as `{"title__contains": "launch", "views__gte": 10}`. A bare field name means `eq` |
| `sort` | A sortable field, `id`, `created_at` or `updated_at`. Prefix with `-` to sort descending |
| `limit` | 1 to 1000, default 100 |
| `offset` | Default 0 |
| `fields` | Only return these fields. Defaults to every field you may read |
| `reveal` | Return plaintext for sensitive fields you may read. Charter ignores this unless `CHARTER_REVEAL_SECRETS=true`. Defaults to false |

Operators: `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `in`, `nin`, `is_null`, `is_not_null`, `like`, `ilike`, `contains`, `starts_with`, `ends_with`. `in` and `nin` take a list. `is_null` and `is_not_null` take `true`.

The result holds a page of records under `data` and the total under `meta`. Sorting, paging and projection have their own arguments, so `fields`, `include`, `_sort`, `_limit` and `_offset` are refused as filter keys.

A stored sensitive field comes back as `"••••••••"`. An empty field comes back as `null`. Charter refuses sort and every filter except `is_null` and `is_not_null` on a sensitive field.

### `get_record`, `create_record`, `update_record`, `delete_record`

- `get_record` takes `resource`, `id`, optional `fields`, and optional `reveal`.
- `create_record` takes `resource` and `attributes` (field values keyed by field name). Fields left out get their defaults.
- `update_record` takes `resource`, `id` and `attributes`. It is a partial update: fields left out keep their values.
- `delete_record` takes `resource` and `id`. It soft-deletes the record, so the record disappears from reads, and the caller's delete row filters still apply. It is marked destructive for clients that ask for confirmation.

A record outside the caller's row filters behaves as if it doesn't exist (`No posts record matched that id`). Reading or writing a field the role doesn't allow is refused with the field named. Writing `"••••••••"` to a sensitive field is refused. `reveal: true` returns plaintext only when the caller can read the field and `CHARTER_REVEAL_SECRETS=true`.

> [!INFO]
> Claim-scoped filters, such as "rows you own", work over HTTP because every call carries the token's user id.

## Registry tools

Offered on stdio, and over HTTP to holders of the admin role. They call the same actions as the console commands, so they follow the same rules. Records can be referred to by id or by name, and users by email.

- Resources: `resources_list`, `resources_view`, `resources_create`, `resources_enable`, `resources_disable`, `resources_delete`
- Fields: `fields_list`, `fields_view`, `fields_create`, `fields_update`, `fields_delete`, `fields_attach`, `fields_update_binding`, `fields_detach`
- Roles: `roles_list`, `roles_view`, `roles_create`, `roles_update`, `roles_delete`, `roles_assign`, `roles_revoke`
- Permissions: `permissions_list`, `permissions_view`, `permissions_grant`, `permissions_update`, `permissions_revoke`
- Users: `users_list`, `users_view`, `users_update` (name, email and roles; passwords can't be changed here)
- Ledger: `ledger_list`, `ledger_view`, `ledger_history`, `ledger_summary`
- Config: `config_export`, `config_import`
- Webhooks: `webhooks_list`, `webhooks_view`, `webhook_deliveries_list`, `webhook_delivery_view` (read-only, environment variable names only)

Pass the pieces you already know on the create and grant tools, instead of one call per step:

- `resources_create` takes `fields`. Each item is a field (`name`, `content_type`, `display_name`, `description`, `enum_values`, `relation`, `sensitive`) plus its binding rules (`required`, `sortable`, `searchable`, `unique`, `default_value`, `validations`, `generated_from`). A new name is created and attached. An existing field is attached when `content_type`, `enum_values` and `relation` agree with it; `display_name` and `description` stay as they are. Duplicate names are refused. The result includes the resource and its fields, same as `resources_view`.
- `fields_create` takes `resource` and `binding` to attach the new field in that call. `binding` without `resource` is refused. `fields_attach` attaches a field that already exists. `fields_create` and `fields_update` accept `sensitive`. Relation fields cannot be sensitive. Charter refuses unique, searchable, sortable, and `generated_from` on a sensitive field.
- `permissions_grant` takes `action` as one action (`"read"`) or a list (`["create", "read", "update", "delete"]`). A list grants each action with the same fields, filters, checks and description. One action returns `permission`. A list returns `permissions`. An empty list or a repeated action is refused before anything is granted.
- `roles_create` takes `permissions` (each like `permissions_grant`, without `role`) and `users` (ids or emails). Both are resolved before the role is written. The result includes `permissions` and `assignments` when those arguments were sent.
- `roles_assign` and `roles_revoke` take `user` as one id or email, or a list. One user returns a message. A list returns `assignments` or `revocations`, naming who changed and who already had, or lacked, the role.

`config_import` previews by default. It writes only when `apply` is set, and pruning also requires `confirm_prune`.

> [!DANGER]
> `resources_delete` drops the resource's data table, and `config_import` with `prune` deletes whatever is missing from the file. These and the other destructive tools are marked that way for clients that ask for confirmation.

## Configuration

| Variable | Default | Effect |
| --- | --- | --- |
| `CHARTER_ADMIN_ROLE` | `admin` | Operator admin role: registry tools over `/mcp` |
| `CHARTER_AUTH_MODE` | `password` | `password` (email/password) or `sso` (social providers only) |
| `CHARTER_ALLOW_SIGNUP` | `false` | Allow self-registration via API/UI (and SSO first-login create) |
| `CHARTER_DEFAULT_ROLE` | unset | Role name assigned to newly created users when set |
| `CHARTER_TOKEN_TTL` | `2592000` (30 days) | Lifetime of newly issued access tokens, in seconds |
| `CHARTER_TOKEN_CACHE_TTL` | `300` | How long a validated token is cached before it is checked again. Revocation and role changes clear the cache |
| `CHARTER_TOKEN_KEY` | derived from `APP_KEY` | 32-byte hex key that signs access tokens |
| `CHARTER_REGISTRY_TTL` | `30` | How long a process trusts its snapshot of resources, fields and permissions |
| `CHARTER_DOCS_CACHE_TTL` | `30` | How long generated `/docs` Markdown, `/llms.txt`, and OpenAPI stay in the cache. `0` renders them on every request. Schema edits drop the cache immediately |
| `CHARTER_AUTO_MIGRATE` | `true` | Run pending migrations on boot, including for `mcp:stdio` |
| `CHARTER_REVEAL_SECRETS` | `false` | Allow `reveal: true` to return plaintext for sensitive fields. When false or unset, Charter ignores reveal and keeps the mask |
| `CHARTER_LICENSE` | unset | Opaque license token generated like `APP_KEY`. Required on public hosts; private and local hosts may omit it. Charter keeps serving when unlicensed and warns in logs and the console |
| `CHARTER_LICENSE_VERIFY_URL` | `https://chartermcp.com/api/licenses/verify` | Supporting-site endpoint that reports whether `CHARTER_LICENSE` is valid for the current host |

## License

`charter new` writes a random `CHARTER_LICENSE` with the same generator as `APP_KEY`. The value is an opaque token, not an encryption key. Private hosts skip the remote check: `localhost`, IP addresses, single-label names, development TLDs such as `.test`, development subdomains such as `staging`, and preview hosts such as `*.ngrok.io`. A nonstandard port does not make a host private. `APP_ENV=testing` stays quiet while the deployment host is private.

On a public host, Charter `POST`s JSON to `CHARTER_LICENSE_VERIFY_URL`:

| Field | Meaning |
| --- | --- |
| `license` | Current `CHARTER_LICENSE` |
| `host` | Public hostname being served |
| `version` | Charter version |

The response JSON is:

| Field | Meaning |
| --- | --- |
| `valid` | Whether the token is licensed for this host |
| `licensed_host` | Host currently bound to the key, if any |
| `reason` | `ok`, `unknown`, `unlicensed`, or `wrong_host` |

A successful result is cached for one hour. If a later refresh fails, Charter keeps the last successful result and does not nag. Subdomains of a licensed host count as a match. An unlicensed public host still serves REST, MCP, docs, and the console; operators see a log warning and a console banner. `charter license:status` prints the host class, cached result, and last check time.

## Telemetry

Every tool call runs in an `mcp.tool` tracing span with these attributes:

| Attribute | Value |
| --- | --- |
| `tool` | The tool name |
| `mcp.transport` | `stdio` or `http` |
| `user.id` | The token's user (HTTP only) |
| `mcp.admin` | Whether registry tools were offered (always `true` on stdio) |

Spans are exported with the rest of the application's traces when `OTEL_EXPORTER_OTLP_ENDPOINT` is set.

## Compared with the CLI and REST

The registry tools mirror the `resources:*`, `fields:*`, `roles:*`, `permissions:*`, `users:*`, `ledger:*` and `config:*` console commands. Self-service signup and token issue also exist on the HTTP API and web UI when configured. The record tools are the MCP counterpart to REST `/v1` and enforce the same permissions. They don't offer full replacement (`PUT`) or anonymous access.

## Next steps

- [REST API](/docs/rest-api)
- [Roles and permissions](/docs/roles-and-permissions)
- [CLI](/docs/cli)
