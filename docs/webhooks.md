Charter POSTs signed JSON to a webhook URL when a system event matches the subscription.

The CLI and the console can create, edit, enable, disable, delete, ping, and retry. MCP can list webhooks and deliveries. Secret values stay in the environment.

![Adding a webhook in the console](/videos/docs/webhooks-add-console.mp4)

## Add a webhook

Set `CHARTER_WEBHOOK_SECRET` before the first delivery. `charter new` fills a blank value. Charter signs with that secret unless the webhook names a different `secretEnv`.

:::tabs
:::tab Console

Open `/console/webhooks`. The list stays empty until you create an endpoint.

![The empty webhooks list in the console](/images/docs/webhooks/dark/empty.png)

Click New webhook. Enter a name and an `https` URL. Pick events from the catalog. `record.*` matches every record action.

![The new webhook form with notify, the destination URL, and record.* selected](/images/docs/webhooks/dark/drawer-filled.png)

Click Create webhook. The list shows the endpoint, its events, and whether it is enabled.

![The webhooks list after creating notify](/images/docs/webhooks/dark/list.png)

Open the webhook to see deliveries. Test ping queues a signed request. Retry resends a failed delivery.

![The notify webhook detail page](/images/docs/webhooks/dark/detail.png)

:::tab CLI

`charter webhooks:create` asks for a name, a URL, and events when you omit them. The picker lists catalog values, with `record.*` already selected.

```sh
charter webhooks:create
```

`charter webhooks:list` shows the new row. `charter webhooks:view notify` shows the URL, events, and the secret environment variable name.

You can also pass the name, URL, and events on the command line.

```sh
charter webhooks:create notify https://hooks.example.com/charter 'record.*'
```

![Adding a webhook from the CLI](/videos/docs/webhooks-add-cli.mp4)

:::

## Config file

```toml
[[webhooks]]
name = "notify"
url = "https://hooks.example.com/charter"
enabled = true
events = ["record.*", "resource.created"]
headers = [
  { name = "Authorization", valueEnv = "CHARTER_WEBHOOK_NOTIFY_AUTH" },
]

[[webhooks]]
name = "billing"
url = "https://billing.example.com/charter"
enabled = true
events = ["record.created"]
secretEnv = "CHARTER_WEBHOOK_BILLING_SECRET"
```

`events` names system events such as `record.created`, and `*` wildcards such as `record.*`. In the console and the interactive CLI you pick from that catalog, so a typo cannot become a subscription. Header values and `secretEnv` are environment variable names. `config:export` writes those names only.

By default Charter signs with `CHARTER_WEBHOOK_SECRET`. Set `secretEnv` when one endpoint needs its own secret. Charter computes HMAC-SHA256 over the exact JSON body and puts the digest in `Signature`. The secret itself is not sent. Retries reuse the same `Webhook-Id`.

A delivery succeeds when the destination returns `2xx`. A redirect counts as a failed attempt. Charter does not follow `Location`. It tries a failed attempt twice more, after 10 seconds and then after 100 seconds. If the job dies, the delivery is marked `failed` and can be retried by hand. Retry works only on a `failed` delivery. A missing required environment variable fails the delivery. Charter does not send an unsigned request.

A `record.updated` payload carries the written `attributes` and a `changes` map of `{old, new}` for each field that changed. Sensitive fields and secret-looking names such as `api_key` and `access_token` are `[redacted]` in both. Quantity names such as `max_tokens` stay visible.

The URL must be `https`, except `http` on loopback in local and testing. Charter refuses private and link-local destinations, including IPv4-mapped IPv6 addresses. DNS lookup is bounded.

## CLI

| Command | Arguments | What it does |
| --- | --- | --- |
| `webhooks:list` | | List webhooks |
| `webhooks:create` | `[NAME] [URL] [EVENTS]` | Create a webhook. `EVENTS` is a comma-separated list of catalog values. Omit it to pick from a list |
| `webhooks:view` | `[NAME]` | Show a webhook, including environment variable names |
| `webhooks:update` | `[NAME]` | Update URL, events, or `secretEnv` |
| `webhooks:delete` | `[NAME]` | Delete a webhook |
| `webhooks:enable` | `[NAME]` | Enable a webhook |
| `webhooks:disable` | `[NAME]` | Disable a webhook |
| `webhooks:deliveries` | `[NAME]` | List recent deliveries |
| `webhooks:delivery` | `[ID]` | Show a delivery and its attempts |
| `webhooks:test` | `[NAME]` | Queue a signed ping |
| `webhooks:retry` | `[ID]` | Retry a failed delivery |

```sh
charter webhooks:create notify https://hooks.example.com/charter 'record.*'
charter webhooks:test notify
```

`charter serve` starts a queue worker unless `QUEUE_CONNECTION` is `sync` or `discard`. The default connection is `database`. If you run workers yourself, keep `charter queue:work` running. Keep `charter serve` as the only process that starts a worker. `npm run dev` uses the worker `serve` already starts. `npm run dev:queue` starts a worker for a process that is not `serve`, and it does nothing when the connection is `sync` or `discard`.

## Console

`/console/webhooks` lists each endpoint, any missing environment variables, and the last delivery status. Create and edit pick events from the catalog. The detail page shows deliveries and attempts, and it has Test ping. Retry appears only on a failed delivery.

## MCP

MCP tools are read-only: `webhooks_list`, `webhooks_view`, `webhook_deliveries_list`, `webhook_delivery_view`. They return environment variable names. They do not return values.

## Next steps

- [Config file](/docs/config-file)
- [CLI](/docs/cli)
- [MCP](/docs/mcp)
