---
name: changelog
description: Write or update Charter's changelog. Use when adding entries for merged work, preparing a release (moving Unreleased into a version), or editing release notes. Covers CHANGELOG.md (Keep a Changelog 1.1.0); the charterapp.dev changelog page reads that file.
---

# Writing Charter's changelog

**One source of truth:** `CHANGELOG.md` at the repo root.

- The release workflow copies the `## [X.Y.Z]` section for the tag into the
  GitHub release notes and fails the release if that section is missing.
- `sites/charterapp.dev` embeds and parses that same file for
  `charterapp.dev/changelog/`. Do not duplicate release notes in Rust.
- Local `cargo` syncs it via `build.rs`. Docker/Wrangler only see the site
  package directory, so CI and `just site-*` run
  `sites/charterapp.dev/scripts/sync-changelog.sh` first (writes
  `content/CHANGELOG.md`, gitignored).

When a release ships, also bump `CHARTER_RELEASE` and `CHARTER_RELEASE_DATE` in
`sites/charterapp.dev/src/site.rs` so install pills and docs match the latest
released section (a site test fails if they drift).

## Format: Keep a Changelog 1.1.0

Follow https://keepachangelog.com/en/1.1.0/ for structure.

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

## Writing style

Entry prose is plain, specific, and verb-led. Structure stays Keep a Changelog;
the sentences lead with what changed for the reader.

### One idea, complete sentence

- One bullet = one change. End with a period.
- Length follows the idea, not a word count. Short for API adds
  (“Added the `foo` helper.”); longer when you need a condition
  (“, if …”, “, when …”, “, after …”).
- Write for someone using Charter. Say what they can do or what behaves
  differently, not which module changed.
- Only claim what the code and release actually do. Check against the code or a
  real run before you write. Don’t mention signing, notarization, SBOMs, or
  container images until a release has shipped them.
- Plain words. No hype (“powerful”, “seamless”, “blazing”), no internal
  shorthand, no PR/issue numbers or author names.
- Leave out changes users can’t see: refactors, tests, CI, dependency bumps
  that change nothing for users.

### Lead with the kind of change

Repeat the verb even under a matching `###` heading so a bullet still reads
clearly when copied alone (for example into GitHub release notes).

| Kind | Opening | Example |
| --- | --- | --- |
| New capability | Added / Added the / Added support for / Added a | Added the `--apply` flag to `charter import config`. |
| New capability | Added support for … | Added support for Postgres via `DATABASE_URL`. |
| New possibility | It’s now possible to … | It’s now possible to revoke API keys from the CLI. |
| Behavior change | Subject + now / no longer | `charter serve` now logs its version at startup. |
| Behavior change | Gerund subject | Saving a draft now requires an elevated session. |
| Improvement | Improved / Reduced | Improved the performance of record list queries. |
| Dependency bump | Updated X to Y. | Updated Tokio to 1.40. |
| Removal | Removed … | Removed the legacy `/v0` routes. |
| Deprecation | Deprecated … | Deprecated the `CHARTER_OLD_FLAG` env var. |
| Bug | Fixed a bug where … | Fixed a bug where `charter import config` wasn’t applying field renames. |
| Crash / exception | Fixed an error that could/occurred when … | Fixed an error that could occur when starting with an empty config. |
| Security | Fixed a … vulnerability. | Fixed a high-severity SQL injection vulnerability. |

Prefer `Fixed a bug where …` for wrong behavior and `Fixed an error that …` for
exceptions or crashes. Describe the symptom, not the patch.

### Bug and behavior grammar

- Progressive aspect for ongoing wrongness: “wasn’t getting updated”,
  “weren’t being respected”, “wasn’t applying”.
- Put conditions at the end: `, if …`, `, when …`, `, after …`.
- Name UI labels and user-facing strings in curly double quotes: “Apply”,
  “Dry run”.
- Use curly apostrophes in prose: wasn’t, it’s, users’.

### Code and identifiers

Put every command, flag, env var, path, endpoint, file name, header, and code
identifier in backticks: `charter import config`, `--apply`, `DATABASE_URL`,
`/v1`, `charter.toml`, `User-Agent`. The site renders backticks as inline code.

### Ordering inside a version

Within each Keep a Changelog section, put the most user-facing items first.
Across a whole release write-up, the natural reading order matches the section
order above (Added → Changed → … → Fixed → Security).

### Examples (good vs weak)

```md
# Good
- Added support for Postgres via `DATABASE_URL`.
- `charter dev` now prints the address it is bound to when `--host` is not loopback.
- Fixed a bug where webhooks weren't retrying after a 5xx response.

# Weak — theme, not symptom; or fragment without a verb
- Updated the webhook worker module.
- Webhook retry improvements
- Postgres support
```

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
2. Bump `CHARTER_RELEASE` and `CHARTER_RELEASE_DATE` (ISO date) in
   `sites/charterapp.dev/src/site.rs` to match that version heading.
3. The workspace version bump itself is `just release-prep X.Y.Z` (see
   `docs/RELEASING.md`).

## Check your work

```sh
# The release workflow's extraction must print the new section's bullets.
awk -v v="X.Y.Z" 'index($0, "## [" v "]") == 1 { f = 1; next } f && /^## \[/ { exit } f { print }' CHANGELOG.md

# Site parses CHANGELOG.md and asserts CHARTER_RELEASE matches the latest entry.
cd sites/charterapp.dev && cargo test -q changelog && cargo fmt --check && cargo clippy --all-targets -- -D warnings
```
