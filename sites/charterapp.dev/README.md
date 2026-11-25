# Charter site (superseded)

> **Superseded by [`www/`](../../www/).** New marketing, docs, accounts, and
> license purchases land in the Laravel app. Keep this Topcoat package only
> until Laravel Cloud is cut over to `www/`.

The marketing site and docs for Charter, the API runtime built for MCP.

It lives in the [snaapi/charter](https://github.com/snaapi/charter) monorepo at
`sites/charterapp.dev/`. It is built with Topcoat (Rust SSR) and was deployed on
Laravel Cloud at https://charterapp.dev.

This package is not a member of the root Cargo workspace, because it pins
different Rust and Topcoat versions. Use the toolchain in this directory, or
the root `just site-*` recipes.

## Quick start (from monorepo root)

```bash
just site-dev                 # topcoat asset bundle + topcoat dev
# or:
cd sites/charterapp.dev
cargo install topcoat-cli@0.12.0 --locked     # once, same release as the topcoat crate
topcoat asset bundle
topcoat dev                   # http://127.0.0.1:8080, or PORT if set
```

```bash
just site-build               # release binary + dist/assets
# or from this directory:
npm run build
npm run start                 # PORT=8080, binds :: when HOST is unset
```

## Installer (`/install.sh`)

The site serves `GET https://charterapp.dev/install.sh` from
`src/install.sh.in`. The script downloads release artifacts from
`downloads.charterapp.dev` (see the root `docs/RELEASING.md`).

```bash
curl -fsSL https://charterapp.dev/install.sh | sh
```

## Deploy (Laravel Cloud)

Cloud deploys this directory from `main`. The build command has to be
`bash scripts/cloud-build.sh`, and the start command `charter-site`. Leave
`HOST` unset so the process binds `::`.

```bash
just site-verify              # fmt, clippy, tests
```

Deploy details are in [DEPLOY.md](./DEPLOY.md). Who owns what, and the site's
conventions, are in [CONTRIBUTING.md](./CONTRIBUTING.md).

## Layout

```
src/                 Topcoat app
assets/              CSS tokens, brand, fonts, favicons, OG
content/docs/        Docs markdown
scripts/cloud-build.sh   Laravel Cloud build (binary + dist/assets)
DEPLOY.md            Environment settings, health check, DNS
```

## Env

| Variable | Default | Purpose |
| --- | --- | --- |
| `HOST` | `::` | Bind address. Leave unset on Laravel Cloud. |
| `PORT` | `8080` locally | Listen port. Cloud sets `PORT` and that value wins. |
| `SITE_ORIGIN` | `https://charterapp.dev` | Absolute canonical and Open Graph URLs |
| `DOWNLOADS_BASE_URL` | `https://downloads.charterapp.dev` | CDN origin written into `/install.sh` |
