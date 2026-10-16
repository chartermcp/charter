# Charter site

Marketing site and docs for **Charter** — an API runtime built for MCP.

Lives in the [snaapi/charter](https://github.com/snaapi/charter) monorepo at
`sites/charterapp.dev/`. Built with **Topcoat** (Rust SSR), deployed to
**Cloudflare Containers** at **https://charterapp.dev**.

This package is **not** a member of the root Cargo workspace (different Rust /
Topcoat pins). Use the site toolchain under this directory, or the root
`just site-*` recipes.

## Quick start (from monorepo root)

```bash
just site-dev                 # topcoat asset bundle + topcoat dev
# or:
cd sites/charterapp.dev
cargo install topcoat-cli     # once
topcoat asset bundle
topcoat dev                   # http://127.0.0.1:3000 or PORT
```

```bash
just site-build               # release binary + assets
# or from this directory:
npm run build
npm run start                 # HOST=0.0.0.0 PORT=8080
```

## Installer (`/install.sh`)

`GET https://charterapp.dev/install.sh` is served by the **Cloudflare Worker**
(shell text built in `worker/src/install-sh.ts`), not the Rust Topcoat
container — so a `curl | sh` install does not wake Containers. The script
downloads release artifacts from `downloads.charterapp.dev` (see root
`docs/RELEASING.md`).

```bash
curl -fsSL https://charterapp.dev/install.sh | sh
```

## Deploy (Cloudflare Containers)

From the monorepo root:

```bash
just site-verify              # local Worker bundle check (no auth)
just site-deploy              # wrangler deploy (Docker + CLOUDFLARE_API_TOKEN)
```

Or from this directory:

```bash
npm install
npm run cf:verify
npm run cf:login              # or export CLOUDFLARE_API_TOKEN
npm run deploy
```

Details: [DEPLOY-CLOUDFLARE.md](./DEPLOY-CLOUDFLARE.md). Ownership and
conventions: [CONTRIBUTING.md](./CONTRIBUTING.md).

## Layout

```
src/                 Topcoat app
assets/              CSS tokens, brand, fonts, favicons, OG
content/docs/        Docs markdown
worker/              Cloudflare Worker (container proxy)
Dockerfile           Container image (build context = this directory)
wrangler.jsonc       Containers + custom domain (charterapp.dev)
mockup/              Approved design reference (not shipped at runtime)
```

## Env

| Variable | Default | Purpose |
| --- | --- | --- |
| `HOST` | `0.0.0.0` | Bind address |
| `PORT` | `8080` | Listen port |
| `SITE_ORIGIN` | `https://charterapp.dev` | Absolute canonical / OG URLs |
| `CLOUDFLARE_API_TOKEN` | — | CI deploy (never commit) |
| `CLOUDFLARE_ACCOUNT_ID` | — | Optional account selection for Wrangler |
