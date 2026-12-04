# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Backend developers building APIs that both agents and people call. They need an API that agents can call over MCP, with the same records also reachable over REST and from a CLI. They want to define that API once instead of hand-writing models, routes, validation and permission rules for every resource.

## Product Purpose

Charter is the API runtime built for MCP. You build the API over MCP, and Charter has an automatic MCP server for the resources you define. Resources, fields, and permissions can live in one `charter.toml`. Version-control that file if you want, then apply it to the runtime to change the API. Charter serves the API from that definition, with reference docs and an OpenAPI spec. The admin console is in the binary and mounts when a license key allows it.

charterapp.dev is the marketing site and docs for Charter. It is in launch mode for the 1.0 alpha (current release: `1.0.0-alpha.2`, set once in `CHARTER_RELEASE` in `src/site.rs`). Success means a visitor downloads Charter and runs `charter dev`. The docs then carry them from install to a working API.

## Positioning

Three pillars:

1. **MCP to build, MCP to serve.** Admin MCP (`charter mcp`, `/mcp`) shapes resources, fields, and permissions. Resource MCP (`charter mcp api`, `/v1/mcp`) is the automatic MCP server for those resources. Agents call records under the same roles as REST.
2. **Keep the definition in git when you want.** `charter.toml` is optional. Export for portability and GitOps; apply when the file should become the live API. Skip it when MCP, the CLI, or HTTP is enough. The same definition fills reference docs and an OpenAPI spec at `/docs`, `/openapi.json`, `/openapi.yaml`, and `/llms.txt`.
3. **Roles and permissions.** A permission gives one role one action on one resource, with field lists and row filters. REST and MCP enforce it on every request.

The feature section then lists, in order: docs and OpenAPI as one item, the CLI, database tables and schema migrations, queues, disabling a resource, one-SQL resource reads, webhooks, realtime Server-Sent Events on resource GETs, OpenTelemetry, config checks, dry-run imports, and CSV or Excel import. It is a title-and-body inventory with hairline rows, not equal cards, and there is no feature count. The closing band is deploy the runtime and shape the API; `charter.toml` is mentioned as optional version control, not a requirement.

## Operating Context

- Developers evaluate Charter in a terminal. `charter dev` prints the REST, OpenAPI, Docs, LLMs, Admin MCP (`/mcp`) and Resource MCP (`/v1/mcp`) URLs and the worker queues for a project. The landing terminal copies that banner exactly.
- `charter.toml` lives in the repo next to the code. Changes go through export, a dry-run plan, then import (`charter import config` with `--apply`).
- Production follows the same shape: deploy the Charter runtime (binary or container image), then apply config. The schema is not baked into a custom image.
- `charter import config` checks a file before writing, and CLI errors carry codes that can be looked up (`/docs/errors/`).
- Install channels: `curl -fsSL https://charterapp.dev/install.sh | sh`, `brew install --cask snaapi/charter/charter`, and `ghcr.io/snaapi/charter:<version>`. `charter upgrade` updates a script install from `downloads.charterapp.dev/latest.json`; Homebrew stays on `brew upgrade --cask charter`. Alpha and beta tags update the install script and Homebrew; Docker `latest` waits for a stable release.

## Capabilities and Constraints

- Confirmed features (from the landing copy): Admin MCP to shape the schema, Resource MCP for record access, an optional `charter.toml` you can version-control and apply to change the API, REST, reference docs and an OpenAPI spec as one feature (`/docs`, `/openapi.json`, `/openapi.yaml`, `/llms.txt`), roles and permissions, a CLI, resource tables plus `charter migrate`, queues, disabling a resource, one-SQL resource reads, webhooks, realtime Server-Sent Events on the same resource GET paths (`Accept: text/event-stream`), config checks, dry-run import, CSV and Excel import. The same binary for local development and production is mentioned once, at the end.
- Built on standards: JSON:API response shapes, and reference docs with a generated OpenAPI spec served next to the API.
- Site stack: Topcoat 0.12 (Rust SSR), deployed on Laravel Cloud at `https://charterapp.dev`. Static HTML/CSS is preferred, and marketing pages get no hydration.
- Config format: TOML. `charter import config` reads it and `charter export` writes it. A `.yaml` or `.yml` path is refused. The site refers to the file as `charter.toml`. The TOML excerpt on the landing page has been checked with `charter import config`.
- Every Install button points at a single constant (`INSTALL_HREF` in `src/site.rs`).
- Platforms: Linux x86_64/aarch64 (static musl) and macOS arm64/x86_64. No Windows build. Tarballs and `SHA256SUMS` are on `downloads.charterapp.dev`. The GitHub repo is private: never link to it from the site. Do not claim signing, notarization or SBOMs on the site until a release has shipped them.
- Docs prose for config file, resources, roles, REST, OpenAPI, realtime, webhooks and errors matches the open binary. The admin console remains Pro-only and is not documented as available on release builds.

## Brand Commitments

- Name: **Charter**. Tagline: "The API runtime built for MCP." Callout: "Deploy. Configure. Ship." Supporting line: "Shape the API once. MCP, REST, docs, OpenAPI, and OpenTelemetry come with it."
- Voice: plain, factual and specific. Short declarative sentences that say what the product does, with no hype words. Homepage wording lives in `src/home.rs`: each pillar, feature, and closing CTA keeps its headline and a short cause→effect support line; proof blocks and docs carry the detail. Why Charter lives in `content/docs/why-charter.md`.
- Brand marks: `mockup/brand/` → `assets/brand/` (mark on dark, mark on light, app icon). Use the SVGs as they are.
- Header navigation is Documentation and Install. The Documentation link goes to `/docs/`. Changelog is in the footer. `/pricing/` stays reachable by URL and is omitted from navigation. There is no GitHub link.

## Evidence on Hand

- Approved landing and docs reference: `mockup/site/index.html`, `mockup/site/docs.html`.
- Terminal demo of `charter dev` output (landing page).
- Docs prose in `content/docs/`. Why Charter, Install, Quickstart, Define (config, resources, roles), Connect (MCP, REST, OpenAPI, realtime, webhooks), Manage (CLI), Guides and Reference pages are written against the open binary.
- **None yet:** testimonials, customer logos, benchmarks, pricing. Do not fabricate any of these. The changelog follows the root `CHANGELOG.md`.

## Product Principles

1. **One definition, every interface.** Any surface that shows MCP, REST, CLI or OpenAPI should make clear that they all come from the same config.
2. **Show the real thing.** Prefer actual `charter.toml`, terminal output and responses over abstract claims.
3. **No invented specifics.** Install commands, flags, versions and output are copied from the real binary. Anything unconfirmed stays marked as open, not filled in with guesses.
4. **Get developers to a running API.** Every page should lead toward Install or the next docs step.

## Accessibility & Inclusion

- Visible focus on every interactive element. The logo has an `aria-label`, and decorative SVGs are `aria-hidden`.
- At 375px wide the page must not scroll sideways. Wide content such as the terminal scrolls inside its own box.
