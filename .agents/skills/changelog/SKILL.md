---
name: changelog
description: Write or update Charter's changelog. Use when adding entries for merged work, preparing a release (moving Unreleased into a version), or editing release notes. Covers CHANGELOG.md (Keep a Changelog 1.1.0) and the matching changelog page on charterapp.dev.
---

# Writing Charter's changelog

Charter's changelog lives in two places that must say the same thing:

1. `CHANGELOG.md` at the repo root. The release workflow copies the
   `## [X.Y.Z]` section for the tag into the GitHub release notes and fails
   the release if that section is missing.
2. `RELEASES` in `sites/charterapp.dev/src/changelog.rs`, rendered at
   `charterapp.dev/changelog/`. Newest release first.

Update both in the same change.

## Format: Keep a Changelog 1.1.0

Follow https://keepachangelog.com/en/1.1.0/ exactly.

- Keep an `## [Unreleased]` section at the top. New entries go there until a
  release is cut.
- Version headings are `## [1.2.0] - 2026-10-16`: the version without a `v`,
  then an ISO 8601 date.
- Group entries under these section headings only, in this order, and leave out
  empty ones:
  - `### Added` for new features.
  - `### Changed` for changes in existing behavior.
  - `### Deprecated` for features that will be removed.
  - `### Removed` for features removed in this release.
  - `### Fixed` for bug fixes.
  - `### Security` for vulnerability fixes.
- No other headings ("Highlights", "Known limitations", "Internal"). Put
  caveats in a short paragraph under the version heading.
- Don't add version links or comparison links at the bottom. The GitHub repo is
  private, so they would be dead links for readers.

## Writing entries

- Write for someone using Charter, not someone reading the diff. Say what they
  can now do or what behaves differently, not which module changed.
- One sentence per bullet, roughly 10 to 25 words, starting with the thing
  itself ("Webhooks retry…", "`charter dev` prints…").
- Put every command, flag, env var, path, endpoint, file name, header and code
  identifier in backticks: `charter import config`, `--apply`,
  `DATABASE_URL`, `/v1`, `charter.toml`, `User-Agent`. The site renders
  backticks as inline code, so this matters on both copies.
- Only claim what the code and release actually do. Before you write a bullet,
  check it against the code or a real run. Don't mention signing,
  notarization, SBOMs or container images until a release has actually
  shipped them.
- Plain words, no hype ("powerful", "seamless", "blazing"), no internal
  shorthand, no PR numbers or author names.
- Leave out changes users can't see: refactors, tests, CI, dependency bumps
  that change nothing for users.

## Finding what changed

```sh
git describe --tags --abbrev=0               # last tag
git log --oneline <last-tag>..HEAD           # commits since then
gh pr list --state merged --search "merged:>=<date>" --limit 100
```

Read the PR descriptions and diffs for anything user-visible. If a commit's
user-facing effect is unclear, ask instead of guessing.

## Cutting a release

1. Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`, and add a new empty
   `## [Unreleased]` above it.
2. Add a matching `Release` to the top of `RELEASES` in
   `sites/charterapp.dev/src/changelog.rs`. Use the same summary paragraph and
   the same sections and bullets, in the same order. Each section is a
   `Section { title, items }`, and backticks inside the strings render as code.
3. Bump `CHARTER_RELEASE` and `CHARTER_RELEASE_DATE` (ISO date) in
   `sites/charterapp.dev/src/site.rs`.
4. The workspace version bump itself is `just release-prep X.Y.Z` (see
   `docs/RELEASING.md`).

## Check your work

```sh
# The release workflow's extraction must print the new section's bullets.
awk -v v="X.Y.Z" 'index($0, "## [" v "]") == 1 { f = 1; next } f && /^## \[/ { exit } f { print }' CHANGELOG.md

# The site still builds cleanly.
cd sites/charterapp.dev && cargo fmt --check && cargo clippy --all-targets -- -D warnings
```

Then compare `CHANGELOG.md` with `RELEASES` side by side and make sure every
bullet matches.
