# runtime

The `/v1` data plane as a single Tower [`Service`](https://docs.rs/tower-service).

One HTTP request becomes one SQL statement that joins the registry,
permissions, and the resource's data table (Postgres today in the sketch;
SQLite when that dialect path is wired). Auth, resource lookup, field ACL,
row scope, and query parameters are inputs to that statement — not a chain of
middleware, handlers, and follow-up round-trips.

## Status

Scaffold. The service mounts and answers `501 Not Implemented`. Live `/v1`
traffic still goes through `server`'s axum handlers. Cutover is a later swap of
the route table onto this service.

## Tower shape

Patterned after the usual Tower leaf-service layout (see
[Introduction to Tower](https://fettblog.eu/slides/introduction-to-tower/) and
[Inventing the Service trait](https://tokio.rs/blog/2021-05-14-inventing-the-service-trait)):

| Piece | Here |
| --- | --- |
| `Clone` service | [`Runtime`](src/service.rs) — wraps [`kernel::Pool`](../kernel) (Postgres or SQLite) |
| `poll_ready` | Always ready today; later the place to surface pool / concurrency limits |
| `call` | Clone-and-replace, then [`handle`](src/service.rs) |
| Named future | [`ResponseFuture`](src/future.rs) — will drive the SQL when wired |
| `http` + `http-body` | Same abstractions `tower-http` / axum / hyper use |

**Out of date from the 2022 slides (we already use the modern forms):**

- `hyper::Body` → generic `http::Request<B>` / `http_body_util::Full`
- `axum::Server::bind` → `axum::serve` (server crate, not here)
- `make_service_fn` / hyper 0.14 service helpers → axum `Router::nest_service`

**Intentional divergence from the slide “Tower of Services” stack**
(`Logger` → `Timeout` → `Authentication` → `App`): Charter folds
authentication and authorization into the one SQL statement instead of an
`Authentication` `Layer`. Cross-cutting HTTP concerns (tracing, panic recovery,
CORS) stay on the outer axum/`tower-http` stack in `server`.

## Dependencies

`kernel` (pool), `tower-service`, `http` / `http-body` / `http-body-util`,
`bytes`. No axum, no `db`, no `registry` — keep this crate small.

## Intended request shape

```text
HTTP /v1/{resource}[/{id}]
  → parse method, path, query, Authorization / session cookie
  → bind role + action + filters + pagination
  → one SQL (registry ⋈ permissions ⋈ data)
  → JSON:API response
```

Credential material that cannot live in SQL (signed cookies) stays a thin
pre-step that yields a `role` bind; API-key hashes can join `metadata_api_keys`
inside the same statement when that path is wired.
