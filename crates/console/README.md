# Console

Serves the admin console under `/console`, rendered with [Topcoat](https://github.com/tokio-rs/topcoat). It is a client of the same session cookie, record service, and operator check as the HTTP API: a signed-in user can do only what their role allows.

Pages:

- `/console/sign-in` — email and password
- `/console` — overview, with getting-started steps for operators
- `/console/resources` — resources you can read; operators also see the rest of the registry
- `/console/resources/{name}` — records
- `/console/resources/{name}/new` and `/console/resources/{name}/{id}` — create and edit a record
- `/console/registry/new` and `/console/registry/{name}` — create and edit a resource, for operators
- `/console/mcp` — MCP tools and how `/mcp` is configured, for operators
- `/console/import` — recent CSV import runs, for operators
- `/console/webhooks` — registered webhooks, without signing secrets, for operators
- `/console/access/api-keys` — your API keys
- `/console/access/roles` — roles on accounts and the permissions that mention them, for operators
- `/console/access/permissions` — permission rows, for operators
- `/console/access/users` — accounts, for operators
- `/console/monitor/audit` — recent ledger rows, for operators
- `/console/monitor/logs` — application logs are not stored
- `/console/configure/settings` — process settings, with secrets left out, for operators

`/console/assets/style.css` and `/console/assets/runtime.js` are compiled into the binary. The site does not read an asset directory next to the executable.

The console is part of the `charter-pro` binary (`--features pro`). `charter serve` on that build mounts it by default. Turn it off with `--no-console` or `CHARTER_DISABLE_CONSOLE` (`1`, `true`, `on`, or `yes`), including for `charter dev`.
