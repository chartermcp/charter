---
name: changelog
description: Write or update Charter's changelog. Use when adding entries for merged work, cutting a release, or editing release notes. Covers root CHANGELOG.md; charterapp.dev reads that file via www/.
---

# Charter changelog

Edit **`CHANGELOG.md`** at the repo root. That is the only source.

- GitHub Releases copy the `## [X.Y.Z]` section for the tag. Missing section = failed release.
- The site (`www/`) shows the same file at `/changelog/`. Do not rewrite notes in PHP.
- After edits, sync with `just site-sync-changelog` (writes committed `www/content/CHANGELOG.md`).

On release, also set `CHARTER_RELEASE` and `CHARTER_RELEASE_DATE` in `www/config/charter.php` and `www/.env.example`, and in Laravel Cloud for prod.

## Required pass: unslop

After you draft or edit any changelog text, run the **unslop** skill on it before you finish.

Keep facts, versions, dates, and claims. Cut AI tone, filler, and jargon. Prefer short sentences a person would say.

## Voice

Keep every bullet short and easy to skim. Assume the reader uses Charter, not the codebase.

- One bullet = one change. End with a period.
- Lead with a verb: Added, Fixed, Removed, Updated, Deprecated, or Subject + now / no longer.
- Say what the user can do or what broke. Skip module names, PR numbers, and authors.
- Use plain words. No hype. No insider shorthand.
- Skip work users never see: refactors, tests, CI, quiet dependency bumps.
- Only claim what the code really does. Check the code or a real run first.
- Put commands, flags, env vars, paths, and endpoints in backticks.
- Prefer straight quotes in prose (unslop).

### Openings

| Kind | Start with | Example |
| --- | --- | --- |
| New thing | Added / Added support for | Added the `--apply` flag to `charter import config`. |
| Behavior | Subject + now / no longer | `charter serve` now logs its version at startup. |
| Bug | Fixed a bug where | Fixed a bug where webhooks weren't retrying after a 5xx. |
| Crash | Fixed an error that | Fixed an error that could occur with an empty config. |
| Security | Fixed a … vulnerability | Fixed a SQL injection vulnerability. |
| Removal | Removed | Removed the legacy `/v0` routes. |

Describe the symptom, not the patch. Put conditions at the end (`, when …`, `, if …`).

### Good vs weak

```md
# Good
- Added support for Postgres via `DATABASE_URL`.
- Fixed a bug where webhooks weren't retrying after a 5xx response.

# Weak
- Updated the webhook worker module.
- Webhook retry improvements
- Postgres support
```

## Format (Keep a Changelog 1.1.0)

https://keepachangelog.com/en/1.1.0/

- Top section: `## [Unreleased]`. New notes go there until release.
- Version line: `## [1.2.0] - 2026-10-16` (no `v` on the version).
- Use only these groups, in order, and drop empty ones: Added, Changed, Deprecated, Removed, Fixed, Security.
- No extra headings. Short caveats go under the version line as a paragraph.
- No compare links at the bottom (private repo).

Put the most user-visible bullets first inside each group.

## Find what changed

```sh
git describe --tags --abbrev=0
git log --oneline <last-tag>..HEAD
gh pr list --state merged --search "merged:>=<date>" --limit 100
```

Read PRs and diffs for user-visible changes. Ask if unclear. Do not guess.

## Cut a release

1. Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`. Add a fresh empty `## [Unreleased]` above it.
2. Unslop the new section.
3. `just site-sync-changelog` and commit `www/content/CHANGELOG.md` with the root file.
4. Bump `CHARTER_RELEASE` / `CHARTER_RELEASE_DATE` in `www/config/charter.php` and `www/.env.example` (and Cloud env).
5. Bump the workspace version with `just release-prep X.Y.Z` (`docs/RELEASING.md`).

## Check

```sh
awk -v v="X.Y.Z" 'index($0, "## [" v "]") == 1 { f = 1; next } f && /^## \[/ { exit } f { print }' CHANGELOG.md
just site-sync-changelog
cd www && php artisan test --compact tests/Unit/ChangelogParserTest.php tests/Feature/MarketingPagesTest.php
```
