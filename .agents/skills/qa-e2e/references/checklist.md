# Live QA probe checklist

Use as a menu, not a mandatory full pass. Pick probes that match the run’s
focus and the custom schema you built. Deeper HTTP scenario notes live in
[`docs/integration-tests.md`](../../../../docs/integration-tests.md).

## Auth and principals

- [ ] Sign-up / sign-in / sign-out cookie lifecycle
- [ ] API key mint, list, revoke; revoked key → 401 on `/v1`
- [ ] PASETO access token (`meta.accessToken`) and refresh/exchange
- [ ] Invalid Bearer does **not** become anonymous success on private resources
- [ ] Banned user cannot authenticate
- [ ] Operator-only routes reject non-operators (role `admin` alone insufficient)

## Permissions matrix

- [ ] Same resource, two roles: different field allow lists on GET (projection)
- [ ] Write of a disallowed field → validation / forbidden (not silently stored)
- [ ] Action missing for role → 401/403 on create/update/delete/import
- [ ] Row filter `claim: "id"` — user A cannot read/update user B’s rows by UUID
- [ ] Row filter + literal/comparison — datetime/number filters compare correctly
- [ ] `checks` overwrite client-supplied ownership fields on create/update
- [ ] Permission change via registry/CLI takes effect on next `/v1` request

## Resources and fields

- [ ] Required / unique / defaults / generated (`slug`, `trim`, …)
- [ ] Read-only resource rejects writes even if write permissions exist
- [ ] Disabled resource behavior
- [ ] Sparse fieldsets: `?fields=` cannot name forbidden attributes
- [ ] Filter/sort only on permitted searchable/sortable fields

## Relations (all cardinalities)

- [ ] `many-to-one` / `one-to-one` — invalid target UUID rejected; O2O uniqueness
- [ ] `one-to-many` — parent id array rewrite; steal of another parent’s child rejected
- [ ] `many-to-many` — array sync; self-M2M visible from both ends
- [ ] GET hydrates to-many id arrays under **Read** scope of the related resource
- [ ] PUT/PATCH of a Read-filtered id array does **not** detach hidden members
- [ ] M2M cannot add links to related rows outside Read scope
- [ ] `?include=` respects related-resource permissions (no leakage via include)
- [ ] Nested include depth limits and denied intermediate hops

## Query surface

- [ ] `_limit` / `_offset` bounds; empty pages vs 404 on show
- [ ] Operators: `eq`, `neq`, `in`, `nin`, `is_null`, `like` / `ilike` on searchable text
- [ ] `_sort` direction; stable tie-break expectations if documented

## Config / CLI parity

- [ ] Custom TOML import `--apply` matches CLI-built registry behavior
- [ ] Export then re-import does not drop hidden `rel_*` junctions into user resources
- [ ] Example config smoke (`examples/homes.toml` or `examples/config.toml`) as a
      **secondary** scenario only

## Cross-cutting smells (flag these)

- Error bodies that enumerate existence of hidden rows (timing/message IDOR)
- Different status codes for “not found” vs “forbidden” that enable probing
- Include/hydrate returning more than list/get attributes for the same role
- Replace clearing state the caller could not observe on GET
- Registry mutations visible on `/v1` without re-auth when they should not be

## Recording a finding

```markdown
### <short title>
- Severity: bug | security | flaky
- Impact:
- Schema: `.qa-e2e/schema.toml` section / resource names
- Actors: role A key vs role B key
- Repro: curl …
- Expected:
- Actual: status + truncated body
- Happens on: `$BIN --version`, ref …
```
