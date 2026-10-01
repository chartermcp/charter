# Docs

Serves the API documentation site under `/docs`, rendered with [Topcoat](https://github.com/tokio-rs/topcoat) from the same OpenAPI spec the `openapi` crate generates from the live registry.

Pages:

- `/docs` — introduction
- `/docs/auth/{group}` — authentication reference
- `/docs/registry/{group}` — admin registry reference
- `/docs/metadata/{group}` — permanent redirect to the registry path
- `/docs/{resource}` — one resource (properties, filters, examples, and a try-it form)

`/docs/assets/style.css`, `/docs/assets/runtime.js`, and `/docs/assets/try.js` are compiled into the binary. The site does not read an asset directory next to the executable.

Try-it sends the call from the browser. Sign-in posts to `POST /api/auth/token` and stores `meta.token` in `sessionStorage` under `charter.docs.token`. That value is not a cookie and is not posted to any `/docs` route. `POST /docs/prepare` only returns the method, path, content type, and body for an operation that exists in the spec.

`/llms.txt` and `/llms-full.txt` are Markdown from the same live registry. Disable the HTML site with `CHARTER_DISABLE_DOCS` and the Markdown with `CHARTER_DISABLE_LLMS` (or the matching `serve --no-*` flags). `/openapi.json` is unchanged.
