# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Backend developers building APIs for agents and humans alike. They need an API that agents can call over MCP, with the same records also reachable over REST and from a CLI. They want to define that API once instead of hand-writing models, routes, validation and permission rules for every resource.

## Product Purpose

Charter is an API runtime built for MCP. You describe resources once in `charter.toml` (fields, relations, validation, roles and permissions), and one binary serves MCP, REST, an OpenAPI document, reference docs and an admin console from that definition.

charterapp.dev is the marketing site and docs for Charter. It is in launch mode: success means a visitor downloads Charter and runs `charter dev`. The docs then carry them from install to a working API.

## Positioning

Three pillars, with equal weight:

1. **MCP-first, not bolted on.** Charter was designed for agents and humans alike. REST, the CLI and OpenAPI are built on the same definition and are not separate layers.
2. **One file, nothing generated.** `charter.toml` is the only copy of the API. There are no generated models or controllers that can drift out of step with each other.
3. **Deploy the runtime, apply the config.** One binary from laptop to production. Run it on a container host, then apply your config — you do not wrap the schema into an image. It starts on embedded SQLite, and `DATABASE_URL` points it at your own database.

## Operating Context

- Developers evaluate Charter in a terminal. `charter dev` prints the MCP, REST, OpenAPI, Docs and Console URLs for a project.
- `charter.toml` lives in the repo next to the code. Changes go through export, a dry-run plan, then import (`charter import config` with `--apply`).
- Production follows the same shape: deploy the Charter runtime (binary or container image), then apply config. The schema is not baked into a custom image.
- `charter resources validate` reports errors with codes that can be looked up (`/docs/errors/`).
- Install channels are Homebrew or the container image (the exact formulas and tags are still open; see below).

## Capabilities and Constraints

- Confirmed features (from the approved landing copy): MCP server, one file, REST and OpenAPI, API docs at `/docs`, admin console, roles and permissions enforced on every interface, validation, reviewed changes, CSV/Excel data import, embedded SQLite or your own DB via `DATABASE_URL`, single binary.
- Built on standards: JSON:API response shapes, generated OpenAPI, and human-readable docs served next to the API.
- Site stack: Topcoat 0.10 (Rust SSR), deployed to Cloudflare Containers at `https://charterapp.dev`. Static HTML/CSS is preferred, and marketing pages get no hydration.
- Config format: the working config is YAML today, and TOML is planned. The site refers to it as `charter.toml`. The TOML excerpt on the landing page is a translation of a real config and is pending sign-off.
- Every Download button points at a single constant (`DOWNLOAD_HREF` in `src/site.rs`).
- **Undecided:** which platforms and package channels ship with the first release, where checksums and signatures are published, and the specific CLI flags and API details beyond the approved copy. Docs stubs carry these as "Open questions", and they stay open until answered.

## Brand Commitments

- Name: **Charter**. Tagline: "An API runtime built for MCP." Supporting line: "One config file, one binary, every interface your API needs."
- Voice: plain, factual and specific. Short declarative sentences that say what the product does, with no hype words. The approved copy in `mockup/site/` is the source of truth for wording.
- Brand marks: `mockup/brand/` → `assets/brand/` (mark on dark, mark on light, app icon). Use the SVGs as they are.
- Navigation is Docs, Changelog and Download. There is no GitHub link.

## Evidence on Hand

- Approved landing and docs reference: `mockup/site/index.html`, `mockup/site/docs.html`.
- Terminal demo of `charter dev` output (landing page).
- Docs prose in `content/docs/`. Only "Why Charter" is complete. The others are drafts with open questions.
- **None yet:** testimonials, customer logos, benchmarks, pricing, license terms, release version history. The changelog reads "First release coming soon." Do not fabricate any of these.

## Product Principles

1. **One definition, every interface.** Any surface that shows MCP, REST, CLI or OpenAPI should make clear that they all come from the same config.
2. **Show the real thing.** Prefer actual `charter.toml`, terminal output and responses over abstract claims.
3. **No invented specifics.** Unconfirmed install commands, flags, versions and integrations stay marked as open, not filled in with guesses.
4. **Get developers to a running API.** Every page should lead toward Download or the next docs step.

## Accessibility & Inclusion

- Visible focus on every interactive element. The logo has an `aria-label`, and decorative SVGs are `aria-hidden`.
- At 375px wide the page must not scroll sideways. Wide content (the feature rail and the terminal) scrolls inside its own box.
