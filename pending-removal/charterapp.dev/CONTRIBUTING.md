# Contributing to the Charter site

## Ownership

| Area | Owner / source of truth | Notes |
| --- | --- | --- |
| Visual design + copy | `mockup/site/` | Match before improving; do not ship `mockup/design-source/` |
| Brand marks | `mockup/brand/` → `assets/brand/` | Use SVGs as-is |
| CSS tokens | `:root` in `assets/styles.css` | Keep token names (`--bg`, `--surface`, …) |
| Docs prose | `content/docs/*.md` | Stubs stay draft; no invented technical detail. Notes are `> [!INFO]`, `> [!WARNING]` or `> [!DANGER]` followed by `>` lines; add `-` after `]` to start one collapsed. For voice and linking, follow the `docs-writer` skill (`.agents/skills/docs-writer/`) |
| Install links | `src/site.rs` → `INSTALL_HREF` | One constant for every Install button |
| Deploy / domain | `DEPLOY.md` | Production: `https://charterapp.dev` on Laravel Cloud, from `main` |
| Hosting knobs | `HOST`, `PORT`, `SITE_ORIGIN` | Leave `HOST` unset so the process binds `::` |

## Stack

- **Topcoat 0.12** (Rust SSR). Install the matching CLI with `cargo install topcoat-cli@0.12.0 --locked`.
- **Laravel Cloud** Rust runtime. The app root is this directory. Build and start commands are in `DEPLOY.md`.
- Static HTML and CSS where possible. Geist is self-hosted with `font-display: swap`, and marketing pages get no hydration.

## Commands

From the monorepo root (`just site-*`) or from `sites/charterapp.dev/`:

```bash
# Dev
just site-dev               # or: topcoat dev / npm run dev
cargo build && topcoat asset bundle

# Release binary + dist/assets (same script Laravel Cloud runs)
just site-build             # or: npm run build

# Format, lint, and test this package
just site-verify
```

Pushes to `main` deploy on Laravel Cloud. The environment's build command must
be `bash scripts/cloud-build.sh` and the start command `charter-site`. Details,
health checks, and the DNS cutover off the old Worker route are in
[DEPLOY.md](./DEPLOY.md). Preview environments, if you want a URL per pull
request, are turned on in Cloud, not in GitHub Actions.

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
| `/changelog/` | Release history, parsed from the root `CHANGELOG.md` (copied in `build.rs` when that file is visible) |
| `/pricing/` | Hidden plan comparison. No header, footer, or docs nav link. `noindex, nofollow` |
| `/health` | Process health. Body `ok`. |
| `/install.sh` | Shell installer for curl. Served by this binary. |

## Open questions on docs stubs

Each stub page has an **Open questions** block at the top, also listed in its frontmatter. Answer those before adding API specifics. Commands, flags and output on any page must come from the real binary (`charter --help`, a real `charter dev` run). The CLI reference at `content/docs/cli.md` is generated from clap via `charter dump-cli`; after changing CLI flags or help text, run `just site-cli-ref` from the repo root (and `just site-cli-ref-check` to verify). When a release ships, add the entry to the root `CHANGELOG.md`, then bump `CHARTER_RELEASE` and `CHARTER_RELEASE_DATE` in `src/site.rs` so install pills match (a site test fails if they drift from the latest changelog section).

## Design rules (summary)

- Tokens only: bg `#0F0A16`, surface `#191223`, line `#2A2038`, line-strong `#3F3154`, accent `#E5483B`
- Geist + Geist Mono; nav/buttons/footer 16px; mockup copy
- No GitHub link; header nav = Documentation (`/docs/`), Install; footer includes Changelog
- 375px: no page sideways scroll; feature rail + terminal scroll in-box
- Below 480px: hide wordmark
- Focus: 2px red outline; logo `aria-label`; decorative SVGs `aria-hidden`
