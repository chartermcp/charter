# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

People and agents who define an API in Charter and then operate it. The console is for a signed-in user: an operator (`is_admin`) can change the registry, permissions, and settings; any other role can read and edit only the records their permissions allow.

## Product Purpose

Charter is a CLI-first API runtime. One definition of resources, fields, and rules produces the REST API, OpenAPI spec, docs, roles, and permissions. The console at `/console` is the signed-in place to inspect that API and, for operators, to edit it.

## Positioning

The schema is the API. There are no hand-written controllers, so the registry, the HTTP API, and the console cannot describe different products.

## Operating Context

`charter dev` and `charter serve` mount the console when a license key allows it. The same session cookie, record authorization, and operator check as the HTTP API apply. `CHARTER_DISABLE_CONSOLE` or `--no-console` leaves it unmounted.

## Capabilities and Constraints

The console lists resources, records, schema, API keys, MCP, CSV import runs, webhooks, roles, permissions, users, the ledger, and process settings. It does not store application logs. Pages call `ConsoleHost`; they do not touch the database. Operators are admins. A new resource is unreadable until a permission row exists.

## Brand Commitments

The console theme follows snaapi.dev: deep navy, a teal accent with dark text on it, an amber bolt beside the name, and Geist for UI text. No second display font, no gradient, glow, or noise.

## Evidence on Hand

Product description in `README.md`. Console routes in `crates/console/README.md`. Theme tokens in `crates/console/styles.css`. No customer quotes, logos, or case studies are in the repo; do not invent them.
