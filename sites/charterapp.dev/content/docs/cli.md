---
eyebrow: Manage
title: CLI
lead: One binary runs the server and manages everything it serves.
description: The Charter CLI.
next_href: /docs/environment-variables/
next_title: Environment variables
---

## How it connects

Management commands talk to the database named by `DATABASE_URL` directly, the same database the server uses. There is no separate login. Anyone who can reach the database can change the registry. A `.env` in the current directory is loaded automatically.

## Global flags

- `--json` prints machine-readable JSON instead of columns, including for errors
- `-v`, `--verbose` adds logging detail; repeat for more
- `--env-file PATH` loads env vars from another file
- `charter help COMMAND` or `--help` on any command shows its options and examples

## Run

- `charter setup` sets up a new project
- `charter dev` runs the server in development mode and seeds a dev admin
- `charter serve` runs the server for production
- `charter mcp` runs the MCP server over stdio
- `charter work` runs a background job worker on its own
- `charter migrate` applies the database schema
- `charter health` checks that Charter is configured to run

## Config

- `charter import config` imports a YAML or TOML config file, as a dry run unless `--apply` is given
- `charter import csv` creates a resource and fields from a CSV header row
- `charter import excel` creates resources and fields from a spreadsheet's sheets
- `charter export` writes the live config to a file, TOML by default

## Schema

- `charter resources` with `ls`, `view`, `create`, `enable`, `disable`, `delete`, `fields`, `attach`, `update-field`, `detach`
- `charter fields` with `ls`, `view`, `create`, `update`, `delete`
- `charter permissions` with `ls`, `view`, `create`, `update`, `delete`
- `charter webhooks` with `ls`, `view`, `create`, `update`, `enable`, `disable`, `delete`

## Accounts and keys

- `charter users` with `ls`, `view`, `create`, `update`, `enable`, `disable`, `delete`
- `charter roles` with `ls`, `view`
- `charter api-keys` with `create`, `ls`, `revoke`
- `charter admin` with `create`, `ls`, `grant`, `revoke`, `key`
- `charter service-account` with `create`, `ls`, `disable`, `enable`, `delete`, `key`

API key plaintext is printed once, when the key is minted. Only its hash is stored.

## Reading records

The CLI manages the registry, accounts and keys. Records themselves are read and written over REST or MCP.

## Errors

Every failure prints a stable code such as `config.invalid_file`, and the process exits with a code for its category. With `--json`, the error is printed as JSON too.
