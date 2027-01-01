---
name: capturing-screenshots
description: Recaptures Charter's dark and light console and docs screenshots from the seeded 90-day dataset. Use when UI, console, docs, or README images change, or when the user asks to refresh screenshots in docs/screenshots/.
---

# Capturing Screenshots

Refresh the established Charter screenshot set after a visible console, docs, or schema change. Keep the same pages, states, viewport, and crop so README and marketing images stay interchangeable.

## Dataset

Capture against a database produced by the default seeder, not a one-off insert.

```sh
charter migrate:fresh
charter db:seed
```

`db:seed` writes:

- 3,642 live records: articles 624, products 501, customers 705, orders 972, tickets 840
- 182 users, 152 verified
- 14 API tokens: 9 active, 2 of those expiring within 7 days, 3 revoked, 2 expired
- 303 ledger entries across `console`, `mcp`, `cli`, and `api`
- `created_at` / `occurred_at` random within the last 90 days
- number fields stored as JSON numbers

The records seeder skips a resource table that already has rows. Use `migrate:fresh` when the counts must match.

Login for console shots:

- Name: `Alex Rivera`
- Email: `alex@chartermcp.com`
- Password: `password123`

The showcase product is SKU `ELC-1080`, name `Mechanical Keyboard Compact`. Look up its id after seeding; do not hard-code a UUID.

## App

Serve Charter on an origin the browser can open. Prefer `http://127.0.0.1:8000`. If that port is already taken, use another free port and leave the other process running.

Confirm the login page belongs to Charter before capturing. Docs samples show the origin the app is serving.

Console routes require the admin account. Theme follows `prefers-color-scheme` only.

## Viewport and crop

Set the capture viewport with CDP before every shot:

```json
{"width": 1440, "height": 944, "deviceScaleFactor": 2, "mobile": false, "scale": 0.6833333333}
```

Raw captures are often wider than the content frame. Crop the top-left `1968×1290` pixels:

```sh
swift .agents/skills/capturing-screenshots/scripts/crop-shot.swift raw.png docs/screenshots/dark/console-overview.png
```

Do not use `sips -c`. It center-crops.

## Theme pairs

For each page state, capture dark and light from the same URL and open drawers or tabs.

1. Emulate `prefers-color-scheme: dark`, then confirm `matchMedia('(prefers-color-scheme: dark)').matches` and `getComputedStyle(document.body).backgroundColor === 'rgb(11, 11, 14)'`.
2. Capture, crop, write `docs/screenshots/dark/<name>.png`.
3. Emulate `light` on that same state. Confirm the media query and `rgb(246, 242, 249)`.
4. Capture, crop, write `docs/screenshots/light/<name>.png`.

If the background color is stale, wait and read it again before capturing.

## Shots

| File | State |
| --- | --- |
| `console-overview.png` | `/console` |
| `console-overview-90d.png` | `/console` |
| `console-users.png` | `/console/users` |
| `console-ledger.png` | `/console/ledger` |
| `console-assistant-metrics.png` | `/console/assistant/metrics` default 7d view, seeded data, no drawer |
| `console-assistant-metrics-drawer.png` | `/console/assistant/metrics` with a conversation row drawer open |
| `resource-schema.png` | `/console/resources/articles` |
| `resource-field-binding.png` | Articles schema with the `slug` row drawer open |
| `resource-records.png` | `/console/resources/products/records` |
| `resource-record-editor.png` | Products record `ELC-1080`, API tab selected |
| `fields-catalog.png` | `/console/fields` |
| `fields-editor.png` | Fields catalog with the `category` row drawer open |
| `docs-overview.png` | `/docs` |
| `docs-resource.png` | `/docs/customers` |
| `docs-action-create.png` | `/docs/customers/create` with cURL selected |

Slug and category rows are `tr.cursor-pointer`. Open the drawer by clicking the closest `tr`.

The create-customer docs page defaults to JSON. Select cURL.

Blur the focused element before the record-editor capture.

## Check

Each output file is `1968×1290`. Dark and light pairs show the same page, drawer, tab, and seeded counts. Both overview files show the overview at `/console`, which has no time windows: attention items, connection details, the resource list, and recent changes.

Leave `docs/screenshots/promo-3d.png` and `docs/screenshots/promo-3d-transparent.png` unchanged unless the user asks to rebuild the promo images.
