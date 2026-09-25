# Docs

Serves the human-readable API documentation site under `/docs`, built from the
same OpenAPI spec the `openapi` crate generates from the live registry.
`handlers.rs` mounts the landing page and per-resource routes such as
`/docs/{resource}` (properties, filters, and example requests/responses).

It also serves `/llms.txt` and `/llms-full.txt` — Markdown generated from the
same live registry for LLM agents. Both surfaces can be disabled with
`CHARTER_DISABLE_DOCS` / `CHARTER_DISABLE_LLMS` (or the matching `serve --no-*`
flags).
