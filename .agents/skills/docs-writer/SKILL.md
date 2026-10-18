---
name: docs-writer
description: >-
  Write or revise Charter documentation and READMEs for beginners. Use when
  creating or editing docs pages (sites/charterapp.dev/content/docs/, docs/),
  README.md files, or other end-user Markdown guides. Not for code comments,
  changelogs (use the changelog skill), commit messages, or UI copy.
---

# Docs writer

Write documentation that a careful beginner can follow without prior jargon.
This skill applies only to documentation pages and READMEs.

## Scope

**In scope**

- `sites/charterapp.dev/content/docs/*.md` (marketing site docs)
- `docs/**/*.md` (repo guides)
- Any `README.md` or `*/README.md` meant for humans

**Out of scope**

- Changelog entries (use the `changelog` skill)
- Commit messages, PR body fluff, code comments, CLI help strings
- Design or UI copy (use `impeccable` when that is the task)

## Voice

- Assume the **minimum** useful level of understanding. Prefer one short
  clarifying phrase over an unexplained term.
- Be approachable. Write like a patient teammate, not a whitepaper.
- **Spell out acronyms on first use** in each page: write the full words, then
  the short form in parentheses. Example: Virtual Private Server (VPS). After
  that, the short form is fine on the same page.
- Prefer plain words. Avoid insider shorthand ("load-bearing", "fails closed",
  "composition root") unless you immediately define it in plain language.
- Keep structure simple: one job per section, short paragraphs, concrete steps.
- Do not invent product behavior. Commands, flags, paths, and defaults must
  match the real binary or existing docs. Unconfirmed detail stays marked as an
  open question on draft pages, not guessed.

## Notes (site docs callouts)

On `sites/charterapp.dev/content/docs/*.md`, use the site note component for
aside guidance. Do not bury warnings in plain paragraphs when a note fits.

Syntax (GitHub-style admonition, rendered by the docs Markdown parser):

```md
> [!INFO]
> Helpful context that is not a hard rule.

> [!WARNING]
> Easy to get wrong; following the wrong path breaks the setup.

> [!DANGER]
> Data loss, credential exposure, or other serious harm.
```

Rules:

- Only `INFO`, `WARNING`, and `DANGER` (any case). Other tags such as `NOTE` or
  `TIP` are **not** notes; the parser leaves them as ordinary blockquotes.
- Body lines stay in the blockquote: each continues with `> `.
- Add `-` after the closing `]` to start collapsed: `> [!WARNING]-`.
- A note may contain paragraphs and bullet lists (nested list items indented).
- Prefer one short note over a long essay. Put steps in the main body.

When to use which tone:

| Tone | Use for |
| --- | --- |
| `INFO` | Optional context, defaults, or a pointer that helps without blocking |
| `WARNING` | Common mistakes, wrong certificates, flags that look right but are not |
| `DANGER` | Irreversible deletes, opening internal networks, shipping with unsafe defaults |

`docs/**/*.md` and GitHub READMEs have no note renderer. There, write the same
idea in plain prose or a short bold lead-in, and do not invent `> [!…]` markup
unless that surface already uses it.

See also `sites/charterapp.dev/CONTRIBUTING.md` (Docs prose row).

## Links and references

When the reader needs host setup that Charter does not own (firewall, Secure
Shell (SSH), systemd, Domain Name System (DNS), certificates), point them at a
reputable guide and include a working link.

Prefer primary or well-known docs, for example:

- Ubuntu Server documentation: https://documentation.ubuntu.com/server/
- DigitalOcean community tutorials: https://www.digitalocean.com/community/tags/initial-server-setup
- Cloudflare product docs: https://developers.cloudflare.com/
- systemd documentation: https://www.freedesktop.org/software/systemd/man/

How to write the link depends on the file:

| Surface | Link form |
| --- | --- |
| `sites/charterapp.dev/content/docs/*.md` | Normal `[label](href)` Markdown links. The site parser turns them into anchors. |
| `docs/**/*.md`, `README.md`, other GitHub Markdown | Normal `[label](https://…)` links. |

For in-site docs, use a relative path and the page title as the label, for
example `[Install](/docs/install/)` or `[Quickstart](/docs/quickstart/)`. Do
not put a bare `/docs/…` path in backticks when it should be navigable.

For external guides, put the resource name in the label and the full `https://…`
URL in the href. Do not invent URLs. Prefer pages you can open or that already
appear in this repo. If you cannot find a solid source, say what to look for
instead of linking a guess.

## Workflow

1. Read neighboring docs for tone and facts (`content/docs/`, `docs/`, related
   READMEs). Match Charter naming (`charter serve`, flag names) to the CLI.
2. Draft or revise the page with the voice, linking, and [Notes](#notes-site-docs-callouts)
   rules above. Reach for a note whenever a mistake is easy or costly.
3. **Always run an unslop pass on the prose you wrote** (after drafting is
   fine). See [Unslop pass](#unslop-pass).
4. Check the page still matches product truth and site conventions
   (`sites/charterapp.dev/CONTRIBUTING.md` for drafts and ownership).

## Unslop pass

Required for every docs/README edit under this skill.

1. If an `unslop` skill is available in the environment, read it and apply it to
   the prose you changed.
2. Otherwise read and apply [reference/unslop.md](reference/unslop.md) (a local
   copy of the pstack unslop rules).

Preserve meaning, structure, code blocks, and factual commands. Fix AI writing
tells only. Do not strip Charter-required callouts (`> [!WARNING]`, and so on)
or invent softer wording that changes the technical claim.
