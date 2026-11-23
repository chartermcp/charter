---
name: docs-writer
description: >-
  Write or revise Charter documentation and READMEs for beginners. Use when
  creating or editing docs pages (sites/charterapp.dev/content/docs/, docs/),
  README.md files, or other end-user Markdown guides. Also use when the user
  asks for Laravel-style / laravel.com/docs voice, progressive disclosure,
  “you may” tutorial prose, or warm confident docs. Not for code comments,
  changelogs (use the changelog skill), commit messages, or UI copy.
---

# Docs writer

Write documentation that a careful beginner can follow without prior jargon.
This skill applies only to documentation pages and READMEs.

Voice and page shape borrow from [laravel/docs](https://github.com/laravel/docs)
(installation, routing, validation, middleware, queues, and similar guides).
Keep Charter's callout tags, linking rules, and unslop pass. See
[references/laravel-voice-examples.md](references/laravel-voice-examples.md) for
before/after rewrites and an AI-speak cheatsheet.

## Scope

**In scope**

- `sites/charterapp.dev/content/docs/*.md` (marketing site docs)
- `docs/**/*.md` (repo guides)
- Any `README.md` or `*/README.md` meant for humans
- Feature guides, getting-started / install / config, cookbook-style pages that
  should feel Laravel-like (tutorial-first, not dry API reference)

**Out of scope**

- Changelog entries (use the `changelog` skill)
- Commit messages, PR body fluff, code comments, CLI help strings
- Design or UI copy (use `impeccable` when that is the task)
- Pure OpenAPI / generated API dumps; legal or security advisories that need
  cold precision only; internal design docs aimed at maintainers only

## Voice

- Assume the **minimum** useful level of understanding. Prefer one short
  clarifying phrase over an unexplained term.
- Be approachable. Write like a patient teammate, not a whitepaper or a dry
  man page. Aim for warm, confident, lightly opinionated prose.
- Address the reader as **you** / **your application**. Reserve **we** for
  product opinion, guided walkthroughs, or shared guidance (`we believe`,
  `we strongly recommend`, `we'll cover`, `let's create…`).
- **Capability verbs (Laravel corpus signal):** default to **`you may`** for
  optional APIs and teaching moves. Use **`you can`** for literal ability or
  outcome (“you can open the app at…”). Use **`you should`** for
  recommendations, correct practice, and safety—not for every optional tip.
  Soften desire with “If you would like…” / “If you wish…”. Prefer “you are
  free to” / “feel free to” over “the implementer may elect…”.
- Light warmth only: occasional `Of course`, `Don't worry`, `Thankfully`,
  `Want to…?`. Never jokes, memes, emoji humor, or fake enthusiasm. Do not
  stack “simply” / “just” / “easily”.
- Progressive disclosure: happy path with defaults → common customization →
  escape hatches → rare edge cases → deep reference tables last.
- Name real files, flags, and paths (`charter.toml`, `.env`, `DATABASE_URL`,
  `charter serve`) so readers navigate by concrete locations.
- **Spell out acronyms on first use** in each page: write the full words, then
  the short form in parentheses. Example: Virtual Private Server (VPS). After
  that, the short form is fine on the same page.
- Prefer plain words. Avoid insider shorthand ("load-bearing", "fails closed",
  "composition root") unless you immediately define it in plain language.
- Keep structure simple: one job per section, short paragraphs, concrete steps.
- Do not invent product behavior. Commands, flags, paths, and defaults must
  match the real binary or existing docs. Unconfirmed detail stays marked as an
  open question on draft pages, not guessed.

### Phrasing cheatsheet

| Intent | Prefer | Avoid |
| --- | --- | --- |
| Optional API | you may / you are free to | you can optionally utilize |
| Desire | If you would like… / If you wish… | Should you desire to… |
| Recommendation | you should | it is recommended that one |
| Sequence | First, … Next, … Finally, … | Step 1: Step 2: (unless a true numbered procedure) |
| Default | By default, … | Out of the box the system will automatically… |
| Frequency | Sometimes you may… | In certain edge-case scenarios… |
| Pointer | check out the … documentation | please refer to the aforementioned |
| Freedom | you are free to choose… | the implementer may elect… |

## Structure

Long feature pages follow a **TOC → intro → quickstart → depth** spine (as in
Laravel routing / validation), not a reference dump:

1. **H1** topic title.
2. **Nested TOC** immediately under the H1 (Markdown bullet list of section
   links). Prefer heading-derived `#anchors` that match the page renderer; do
   not invent bare HTML `<a name>` tags unless that surface already uses them.
3. **Introduction** — 1–3 sentences: what it is, why it exists, what pain it
   removes. Optional `INFO` for a prerequisite or sibling doc.
4. **Quickstart / first concrete path** — concept in 1–3 sentences, then a
   copy-pasteable sample immediately. Narrate with “First,” / “Next,” /
   “Now we are ready…”. Promise the payoff of the overview.
5. **Core workflows**, then **variants** (`###` customization: “If you would
   like…, you may…”), then **advanced / edge cases**, then inventories
   (tables, full rule lists) as appendix-style depth.
6. Optional closing **Next steps** (2–5 follow-on pages or tasks).

Also:

- Prefer task-shaped headings (“Protecting routes”, “Dealing with failed
  jobs”) over abstract nouns alone.
- Cross-link generously at the moment of need; do not re-explain sibling
  topics in full.
- Prefer copy-pasteable fenced examples with language tags. Omit noise with
  `// ...` comments that say what was left out—not empty stubs with no
  context.
- Explanatory content stays in short paragraphs + code; use bullets for TOC,
  next-steps, and inventories—not for essay-length lists.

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
- **Laravel → Charter callout map:**
  - Laravel `> [!NOTE]` (tips, prerequisites, “check out X”, good practice) →
    Charter `> [!INFO]`.
  - Laravel `> [!WARNING]` (sharp edges, security, reserved names, “will not
    work if…”) → Charter `> [!WARNING]`.
  - Irreversible harm, credential exposure, or opening unsafe surfaces →
    Charter `> [!DANGER]` (Laravel’s corpus rarely uses a third tag; escalate
    here when the risk warrants it).
- Do not copy `NOTE` / `TIP` / `IMPORTANT` into Charter site docs.
- Body lines stay in the blockquote: each continues with `> `.
- Add `-` after the closing `]` to start collapsed: `> [!WARNING]-`.
- A note may contain paragraphs and bullet lists (nested list items indented).
- Prefer one short note over a long essay. Put steps in the main body.
- Inline “Note that…” in prose is fine for tiny clarifications without a box.

When to use which tone:

| Tone | Use for |
| --- | --- |
| `INFO` | Optional context, defaults, tip-style asides (Laravel `NOTE`), or a pointer that helps without blocking |
| `WARNING` | Common mistakes, security edges, reserved names, flags that look right but are not (Laravel `WARNING`) |
| `DANGER` | Irreversible deletes, opening internal networks, shipping with unsafe defaults |

`docs/**/*.md` and GitHub READMEs have no note renderer. There, write the same
idea in plain prose or a short bold lead-in, and do not invent `> [!…]` markup
unless that surface already uses it.

See also `sites/charterapp.dev/CONTRIBUTING.md` (Docs prose row).

## Anti-patterns

Avoid these when drafting or revising docs:

- Reference-only dumps with no narrative lead-in (flag lists, tables, or API
  surfaces as the opener). Dry inventories belong *after* the instructional
  spine, not instead of it.
- Passive AI filler: "It is important to note that…", "In today's modern…",
  "This comprehensive guide will walk you through…", "leverages", "utilize",
  "plethora of robust…", empty throat-clearing before the point.
- Jargon without a one-line gloss on first use.
- Walls of prose before the first concrete example or command.
- Corporate whitepaper tone or man-page dryness where a direct `you` sentence
  would do.
- Constant soft-sell stacking (“simply”, “just”, “easily”) or forced humor.
- Inventing product behavior or softening a real `WARNING` / `DANGER` into
  vague advice.
- Config described as abstract “settings” without filenames and keys.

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
2. Draft or revise the page with the voice, [Structure](#structure), linking,
   and [Notes](#notes-site-docs-callouts) rules above. Reach for a note whenever
   a mistake is easy or costly. Skim
   [references/laravel-voice-examples.md](references/laravel-voice-examples.md)
   when the draft still sounds dry or generic.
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
