# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Backend developers building APIs that both agents and people call. They need an API that agents can call over MCP, with the same records also reachable over REST and from a CLI. They want to define that API once instead of hand-writing models, routes, validation and permission rules for every resource.

## Product Purpose

Charter is an API runtime built for MCP. You describe resources once in `charter.toml` (fields, relations, validation, roles and permissions), and one binary serves MCP, REST, an OpenAPI document and reference docs from that definition. The admin console is only in the separate pro build, not in release binaries.

charterapp.dev is the marketing site and docs for Charter. It is in launch mode for the 1.0 alpha (current release: `1.0.0-alpha.1`, set once in `CHARTER_RELEASE` in `src/site.rs`). Success means a visitor downloads Charter and runs `charter dev`. The docs then carry them from install to a working API.

## Positioning

Three pillars, with equal weight:

1. **MCP comes first.** Charter was designed for agents and people from the start. REST, the CLI and OpenAPI are built on the same definition rather than added as separate layers.
2. **One file, nothing generated.** `charter.toml` is the only copy of the API. There are no generated models or controllers that can drift out of step with each other.
3. **Deploy the runtime, apply the config.** One binary from laptop to production. Run it on a container host, then apply your config. The schema is never baked into an image. It starts on embedded SQLite, and `DATABASE_URL` points it at your own database.

## Operating Context

- Developers evaluate Charter in a terminal. `charter dev` prints the REST, OpenAPI, Docs, LLMs, Admin MCP (`/mcp`) and Resource MCP (`/v1/mcp`) URLs and the worker queues for a project. The landing terminal copies that banner exactly.
- `charter.toml` lives in the repo next to the code. Changes go through export, a dry-run plan, then import (`charter import config` with `--apply`).
- Production follows the same shape: deploy the Charter runtime (binary or container image), then apply config. The schema is not baked into a custom image.
- `charter import config` checks a file before writing, and CLI errors carry codes that can be looked up (`/docs/errors/`).
- Install channels: `curl -fsSL https://charterapp.dev/install.sh | sh`, `brew install --cask snaapi/charter/charter`, and `ghcr.io/snaapi/charter:<version>`. Alpha and beta tags update the install script and Homebrew; Docker `latest` waits for a stable release.

## Capabilities and Constraints

- Confirmed features (from the approved landing copy): two MCP surfaces (Admin MCP to shape the schema, Resource MCP for end-user record CRUD), one file, REST and OpenAPI, API docs at `/docs`, webhooks, roles and permissions enforced on every interface, validation, reviewed changes, CSV/Excel data import, embedded SQLite or your own DB via `DATABASE_URL`, single binary.
- Built on standards: JSON:API response shapes, generated OpenAPI, and human-readable docs served next to the API.
- Site stack: Topcoat 0.10 (Rust SSR), deployed to Cloudflare Containers at `https://charterapp.dev`. Static HTML/CSS is preferred, and marketing pages get no hydration.
- Config format: TOML. `charter import config` reads it and `charter export` writes it. A `.yaml` or `.yml` path is refused. The site refers to the file as `charter.toml`. The TOML excerpt on the landing page has been checked with `charter import config`.
- Every Download button points at a single constant (`DOWNLOAD_HREF` in `src/site.rs`).
- Platforms: Linux x86_64/aarch64 (static musl) and macOS arm64/x86_64. No Windows build. Tarballs and `SHA256SUMS` are on `downloads.charterapp.dev`. The GitHub repo is private: never link to it from the site. Do not claim signing, notarization or SBOMs on the site until a release has shipped them.
- Docs prose for config file, resources, roles, REST, OpenAPI, webhooks and errors matches the open binary. The admin console remains Pro-only and is not documented as available on release builds.

## Brand Commitments

- Name: **Charter**. Tagline: "An API runtime built for MCP." Supporting line: "One config file, one binary, every interface your API needs."
- Voice: plain, factual and specific. Short declarative sentences that say what the product does, with no hype words. The approved copy in `mockup/site/` is the source of truth for wording.
- Brand marks: `mockup/brand/` → `assets/brand/` (mark on dark, mark on light, app icon). Use the SVGs as they are.
- Navigation is Docs, Changelog and Download. There is no GitHub link.

## Evidence on Hand

- Approved landing and docs reference: `mockup/site/index.html`, `mockup/site/docs.html`.
- Terminal demo of `charter dev` output (landing page).
- Docs prose in `content/docs/`. Why Charter, Install, Quickstart, Define (config, resources, roles), Connect (MCP, REST, OpenAPI, webhooks), Manage (CLI), Guides and Reference pages are written against the open binary.
- **None yet:** testimonials, customer logos, benchmarks, pricing. Do not fabricate any of these. The changelog follows the root `CHANGELOG.md`.

## Product Principles

1. **One definition, every interface.** Any surface that shows MCP, REST, CLI or OpenAPI should make clear that they all come from the same config.
2. **Show the real thing.** Prefer actual `charter.toml`, terminal output and responses over abstract claims.
3. **No invented specifics.** Install commands, flags, versions and output are copied from the real binary. Anything unconfirmed stays marked as open, not filled in with guesses.
4. **Get developers to a running API.** Every page should lead toward Download or the next docs step.

## Accessibility & Inclusion

- Visible focus on every interactive element. The logo has an `aria-label`, and decorative SVGs are `aria-hidden`.
- At 375px wide the page must not scroll sideways. Wide content (the feature rail and the terminal) scrolls inside its own box.
