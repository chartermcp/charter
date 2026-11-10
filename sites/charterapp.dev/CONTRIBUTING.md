# Contributing to the Charter site

## Ownership

| Area | Owner / source of truth | Notes |
| --- | --- | --- |
| Visual design + copy | `mockup/site/` | Match before improving; do not ship `mockup/design-source/` |
| Brand marks | `mockup/brand/` → `assets/brand/` | Use SVGs as-is |
| CSS tokens | `:root` in `assets/styles.css` | Keep token names (`--bg`, `--surface`, …) |
| Docs prose | `content/docs/*.md` | Stubs stay draft; no invented technical detail. Notes are `> [!INFO]`, `> [!WARNING]` or `> [!DANGER]` followed by `>` lines; add `-` after `]` to start one collapsed. For voice and linking, follow the `docs-writer` skill (`.agents/skills/docs-writer/`) |
| Install links | `src/site.rs` → `INSTALL_HREF` | One constant for every Install button |
| Deploy / domain | `wrangler.jsonc`, `DEPLOY-CLOUDFLARE.md` | Production: `https://charterapp.dev` |
| Hosting knobs | `HOST`, `PORT`, `SITE_ORIGIN` | Configurable; defaults suit Containers |

## Stack

- **Topcoat 0.12** (Rust SSR). Install the matching CLI with `cargo install topcoat-cli@0.12.0 --locked`.
- **Cloudflare Containers** via Wrangler. A Worker proxies requests to the Topcoat image.
- Static HTML and CSS where possible. Geist is self-hosted with `font-display: swap`, and marketing pages get no hydration.

## Commands

From the monorepo root (`just site-*`) or from `sites/charterapp.dev/`:

```bash
# Dev
just site-dev               # or: topcoat dev / npm run dev
cargo build && topcoat asset bundle

# Release binary + assets
just site-build             # or: npm run build

# Verify deploy config (no secrets, no Docker image build)
just site-verify            # or: npm install && npm run cf:verify

# Deploy to Cloudflare Containers (Docker + wrangler auth required)
just site-deploy            # or: npm run deploy / ./scripts/deploy.sh

# Optional: local Worker Preview (same as CI site-preview.yml)
npm run preview -- --name my-branch
```

Auth: `npm run cf:login` or `CLOUDFLARE_API_TOKEN` (see `.env.example`). Never commit secrets.

Pushes to `main` that touch this package deploy automatically through
[`.github/workflows/site-deploy.yml`](../../.github/workflows/site-deploy.yml).
Pull requests that touch this package get an isolated Worker Preview and a
Preview URL comment from
[`.github/workflows/site-preview.yml`](../../.github/workflows/site-preview.yml).
[`.github/workflows/site-preview-cleanup.yml`](../../.github/workflows/site-preview-cleanup.yml)
deletes that Preview when the PR is merged or closed. Both need
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` as repository secrets on
snaapi/charter. The full deploy notes are in
[DEPLOY-CLOUDFLARE.md](./DEPLOY-CLOUDFLARE.md).

## Routes

| Path | Page |
| --- | --- |
| `/` | Landing |
| `/docs/`, `/docs/why-charter/` | Why Charter |
| `/docs/requirements/` | Get started: Postgres, `DATABASE_URL`, database role privileges |
| `/docs/<slug>/` | Docs pages (install, quickstart, guides, …) |
| `/docs/realtime/` | Connect: Server-Sent Events on resource GETs |
| `/docs/webhooks/` | Connect: outbound webhook delivery |
| `/docs/docker/` | Guides: Deploy Charter with Docker Compose |
| `/docs/install-on-ubuntu/` | Guides: install Charter on Ubuntu with systemd |
| `/docs/mutual-tls-cloudflare/` | Guides: mutual TLS with Cloudflare Authenticated Origin Pulls |
| `/docs/vps-setup/` | Alias of `/docs/mutual-tls-cloudflare/` (former combined guide) |
| `/docs/digitalocean-app-platform/` | Guides: DigitalOcean App Platform with managed Postgres |
| `/changelog/` | Release history, parsed from the root `CHANGELOG.md` (synced into `content/` for Docker) |
| `/pricing/` | Hidden plan comparison — no header/footer/docs nav link; `noindex, nofollow` |
| `/health` | Container health |

## Open questions on docs stubs

Each stub page has an **Open questions** block at the top, also listed in its frontmatter. Answer those before adding API specifics. Commands, flags and output on any page must come from the real binary (`charter --help`, a real `charter dev` run). The CLI reference at `content/docs/cli.md` is generated from clap via `charter dump-cli`; after changing CLI flags or help text, run `just site-cli-ref` from the repo root (and `just site-cli-ref-check` to verify). When a release ships, add the entry to the root `CHANGELOG.md`, then bump `CHARTER_RELEASE` and `CHARTER_RELEASE_DATE` in `src/site.rs` so install pills match (a site test fails if they drift from the latest changelog section).

## Design rules (summary)

- Tokens only: bg `#0F0A16`, surface `#191223`, line `#2A2038`, line-strong `#3F3154`, accent `#E5483B`
- Geist + Geist Mono; nav/buttons/footer 16px; mockup copy
- No GitHub link; header nav = Documentation (`/docs/`), Install; footer includes Changelog
- 375px: no page sideways scroll; feature rail + terminal scroll in-box
- Below 480px: hide wordmark
- Focus: 2px red outline; logo `aria-label`; decorative SVGs `aria-hidden`
