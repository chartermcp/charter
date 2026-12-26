# Product surfaces

Inventory the live tree at the start of the hunt. `cargo run -- list` is the CLI source of truth. MCP `tools/list` is the tool source of truth for each caller. HTTP routes live in `src/routes/`. Protocol and error shapes are in `docs/mcp.md` and `docs/cli-errors.md`.

## CLI

Trusted local operator. No token. Records have no CLI commands.

| Area | Commands |
|---|---|
| Registry | `resources:list`, `resources:view`, `resources:create`, `resources:enable`, `resources:disable`, `resources:delete` |
| Fields | `fields:list`, `fields:view`, `fields:create`, `fields:update`, `fields:delete`, `fields:attach` |
| Access | `roles:list`, `roles:view`, `roles:create`, `roles:update`, `roles:delete`, `roles:assign`, `roles:revoke` |
| Permissions | `permissions:list`, `permissions:view`, `permissions:create`, `permissions:update`, `permissions:delete` |
| Users and tokens | `users:list`, `users:view`, `users:create`, `users:update`, `tokens:list`, `tokens:create`, `tokens:revoke` |
| Ledger | `ledger:list`, `ledger:view`, `ledger:history`, `ledger:summary` (`ledger:list --follow` only long enough to see a new row) |
| Config | `config:export --path <temp.toml>`, `config:import --path <temp.toml>` (preview only) |
| MCP | `mcp:instructions`, `mcp:stdio` |
| Other | `list`, `license:status`, `serve`, `assistant` (load or unavailable; a model key is optional), `inspire` |

`resources`, `fields`, `roles`, `permissions`, `users`, `tokens`, and `ledger` without a subcommand are interactive menus. Prefer the colon commands. Pass ids so attach, create, and update do not wait on a prompt. There is no CLI `fields:detach`; detach through the console or MCP `fields_detach`.

Skip `new` in this checkout. It prepares a directory and can write files into the project.

Throwaway writes use unique names such as `qa_cli_<suffix>`. Leave seeded resources, the `admin` role, and `alex@chartermcp.com` in place.

`config:export` defaults to `charter.toml` and refuses to overwrite an existing file. Always pass `--path`. `config:import` defaults to `CHARTER_CONFIG_PATH`, then `charter.toml`. Always pass a throwaway `--path`. Leave `--apply` and `--prune` unused on the seeded DB.

## MCP

| Transport | Auth | Tools |
|---|---|---|
| `POST /mcp` | Bearer token | Record tools for the caller's grants. Admin role also gets registry tools |
| `mcp:stdio` | None | Registry tools only |

The admin role unlocks registry tools. Record access still comes from that role's grants. A caller whose roles hold no permissions gets no tools. Calling a tool the caller was not offered fails with JSON-RPC `tool not found`.

Record tools: `list_records`, `get_record`, `create_record`, `update_record`, `delete_record`.

Registry tools: `resources_list`, `resources_view`, `resources_create`, `resources_enable`, `resources_disable`, `resources_delete`, `fields_list`, `fields_view`, `fields_create`, `fields_update`, `fields_delete`, `fields_attach`, `fields_update_binding`, `fields_detach`, `roles_list`, `roles_view`, `roles_create`, `roles_update`, `roles_delete`, `roles_assign`, `roles_revoke`, `permissions_list`, `permissions_view`, `permissions_grant`, `permissions_update`, `permissions_revoke`, `users_list`, `users_view`, `users_update`, `ledger_list`, `ledger_view`, `ledger_history`, `ledger_summary`, `config_export`, `config_import`.

`config_import` without `apply` must preview only. Preview a throwaway export of the live registry. Leave `apply` and `prune` unset.

## HTTP

- `GET /up`
- `/v1`, `/v1/{resource}`, `/v1/{resource}/{id}`, `OPTIONS` on collection and member
- `/api/auth/token`, `/api/users`, `/api/user`, `/api/user/password`, `/api/auth/token/session`
- `/mcp`
- `/openapi.json`, `/openapi.yaml`, `/.well-known/api-catalog`
- `/docs`, `/docs/errors`, `/docs/{name}`, `/docs/{name}/{action}`
- `/llms.txt`, `/llms-full.txt`, `/docs.md`, `/docs/errors.md`, and `.md` twins when llms is enabled
- `/login`, `/register`, `/logout`, `/account`, `/auth/{provider}/redirect`
- `/console` and the routes in `src/routes/console.rs`

Console config: validate and export. Leave `POST /console/config/import` unused on the seeded DB.

## Cross-surface checks

The same seeded record, grant, and sensitive value should agree across `/v1`, the console, and MCP record tools. CLI and MCP registry writes should show up in the ledger and in the console lists. A permission change on one surface should apply on the next request to the others. Ledger `source` is `cli`, `api`, `mcp`, or `console`.
