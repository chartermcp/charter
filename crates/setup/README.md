# Setup

This crate exposes the logic for the first-run installation flow, used by the `/v1/metadata/setup` endpoint. This crate does not implement HTTP routing or handling. Instead it handles connecting to the database and ensuring the setup state is properly recorded and returning a result to indicate installed or not and all of the related setup state.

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
