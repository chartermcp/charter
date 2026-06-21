# Setup

This crate is the bounded context for first-run installation. It owns the
database logic for recording/reading setup state, used by the
`POST /v1/metadata/setup` endpoint and by the `require_setup` gate middleware —
both of which live in the `api` crate.

- **`Setup` / `LockedInstall`** — connect to the database, read installed state,
  and (under an advisory lock) stamp the singleton `setup` row.

The gate itself is the `api` crate's `require_setup` middleware: it probes
`Setup::is_installed()` on every request to a gated route and 503s until the
`setup` row is stamped. There is no in-process cache — the table is the single
source of truth.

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
