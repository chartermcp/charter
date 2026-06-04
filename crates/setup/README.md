# Setup

This crate is the bounded context for first-run installation. It owns the
database logic for recording/reading setup state (used by the
`POST /v1/metadata/setup` endpoint, whose HTTP handler lives in the `metadata`
crate), the shared `SetupState` ready-flag, and the `require_setup` gate
middleware.

- **`Setup` / `LockedInstall`** — connect to the database, read installed state,
  and (under an advisory lock) stamp the singleton `setup` row.
- **`SetupState`** — a cheap `Arc<AtomicBool>` cache of "is the instance
  installed?", shared (cloned) across every gated router so one `mark_ready()`
  opens them all.
- **`require_setup<S>`** — a generic Axum middleware that 503s any router until
  setup completes. It's generic over the router state via `FromRef`, so both the
  `metadata` registry router and the `api` data-plane/auth surface mount the same
  gate without depending on each other.

## Install serialization

`Setup::lock()` opens a transaction and takes a **transaction-scoped** advisory
lock (`pg_advisory_xact_lock`, key `SNAPSETP`) so concurrent install attempts
across instances serialize. A session-level lock would be wrong here: sqlx
returns the connection to the pool without closing it, so a session lock would
never release. The returned [`LockedInstall`] re-checks installed state inside
the lock and `complete()`s by stamping the singleton row and committing (which
releases the lock). The `_setup_singleton` partial unique index is a backstop,
not the primary mechanism.

## Tables
- `setup` — single row, only `installed_at: date`

```
setup fields:
  installed_at:       date    (existing — stamped only when wizard completes)
  started_at:         date    (new — first /v1/metadata/setup POST)
  installed_by:       string  (new — fk to user.id, the first admin)
  installed_version:  string  (new — the version of Snaapi that was installed)
  api_name:           string  (new — operator-supplied display name)
  api_description:    string  (new — operator-supplied, optional)
```

Singleton invariant: enforce one row via partial unique index in a migration (`CREATE UNIQUE INDEX _setup_singleton ON setup ((true));`). Keep advisory-lock serialization in the handler regardless — the index is a backstop, not the primary mechanism.

The new `installed_version` column gives us something to gate future schema migrations.
