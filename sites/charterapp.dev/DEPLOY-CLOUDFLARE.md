# Deploy Charter to Cloudflare Containers

Production domain: **https://charterapp.dev**

Package path in the monorepo: **`sites/charterapp.dev/`** (this directory).
From the charter repo root you can also use `just site-verify` / `just site-deploy`.

The edge is a **Cloudflare Worker** that proxies to a **Cloudflare Container**
running the **Topcoat** (Rust) site. Local Topcoat development does not require
Docker; deploying the container image does.

---

## What runs where

| Concern | Runtime | Notes |
| --- | --- | --- |
| Marketing + docs HTML | Container (`charter-site`, port 8080) | Topcoat SSR |
| Health probe | Container `GET /health` | Worker readiness |
| `GET /install.sh` | **Worker only** (bundled Text module) | Does **not** proxy to the Rust container |
| Public edge / routing | Worker (`worker/src/index.ts`) | Durable Object + Containers |
| Hashed CSS/fonts/images | `topcoat asset bundle` in image | Next to the binary |
| Custom domain | Wrangler `routes` → `charterapp.dev` | Same Cloudflare account/zone |

---

## Prerequisites

1. Cloudflare account with Workers **and** Containers enabled.
2. Docker (or compatible engine) for `wrangler deploy` image builds.
3. Rust **1.99+** (this package’s `rust-toolchain.toml`). Topcoat 0.10 needs edition 2024.
4. Node 22+ for Wrangler.
5. Auth (pick one; do **not** commit tokens):
   - `npm run cf:login` → `npx wrangler login`
   - or `CLOUDFLARE_API_TOKEN` (+ optional `CLOUDFLARE_ACCOUNT_ID`)

On **snaapi/charter**, GitHub Actions deploy uses repository secrets
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` (see
[`.github/workflows/site-deploy.yml`](../../.github/workflows/site-deploy.yml)).
Those are **new** for the site — they are not the same as the app release R2 /
Homebrew / macOS signing secrets.

---

## Package layout

```
sites/charterapp.dev/
  src/                  Topcoat app (pages, layout, docs)
  assets/               CSS, brand, fonts, favicons, OG
  content/docs/         Docs markdown (article source)
  Dockerfile            linux/amd64 image for Containers
  worker/src/index.ts   Worker: `/install.sh` + Container proxy
  worker/install.sh     Installer script bundled into the Worker (Text module)
  wrangler.jsonc        containers + durable_objects + custom domain + `.sh` Text rule
  scripts/deploy.sh              Deploy wrapper
  scripts/verify-deploy.sh       Fast local verify (no auth)
  scripts/verify-container-image.sh  Optional full Docker build

# monorepo root (not under this package):
.github/workflows/site.yml         PR/push verify (build + cf:verify)
.github/workflows/site-deploy.yml  Auto-deploy on main when sites/** changes
```

`mockup/` and `mockup/design-source/` are design reference only — not shipped.
Docker / Wrangler build context is **this directory**, not the monorepo root.

---

## Local development

From monorepo root:

```bash
just site-dev
```

Or from this directory:

```bash
cargo build
topcoat asset bundle          # writes target/debug/assets
topcoat dev                   # or: npm run dev
# HOST / PORT / SITE_ORIGIN are optional overrides
```

Open http://127.0.0.1:8080 (or the port Topcoat prints).

Install the CLI once: `cargo install topcoat-cli`.

---

## Verify deploy config (no secrets)

Fast check — bundles the Worker and validates bindings; **does not** build the
container image:

```bash
# from monorepo root:
just site-verify

# or from this directory:
npm install
npm run cf:verify
# equivalent: ./scripts/verify-deploy.sh
```

Implementation: `wrangler deploy --dry-run --containers-rollout none`.

Avoid using plain `wrangler deploy --dry-run` for quick verification: Wrangler
still runs a full Docker build for `./Dockerfile` (Rust compile inside the
image), which can take many minutes. Automated runs that time out after ~30–60s
look hung, especially when output is piped to `tail`.

Optional slow check (Docker only; still no Cloudflare auth):

```bash
npm run cf:verify:image
```

---

## Deploy

### Continuous deploy (GitHub Actions)

Pushes to `main` that touch `sites/charterapp.dev/**` (and manual
`workflow_dispatch`) run
[`.github/workflows/site-deploy.yml`](../../.github/workflows/site-deploy.yml),
which deploys the Worker and Container image with Wrangler from this package
directory.

One-time GitHub setup on **snaapi/charter** (Settings → Secrets and variables →
Actions):

| Secret | Purpose |
| --- | --- |
| `CLOUDFLARE_API_TOKEN` | Non-interactive `wrangler deploy` |
| `CLOUDFLARE_ACCOUNT_ID` | Account selection for the action |

Token permissions should cover Workers edit, Containers, and account read for
the zone that hosts `charterapp.dev`. Prefer a scoped custom token; never
commit it.

After secrets are set, merge to `main` (or run the **Site deploy** workflow from
the Actions tab). Confirm with `curl -i https://charterapp.dev/health`.

### Manual deploy

```bash
# from monorepo root:
just site-deploy

# or from this directory:
npm install
npm run build                # optional: release binary + assets locally
npm run cf:verify            # optional: fast wrangler check
npm run cf:login             # or CLOUDFLARE_API_TOKEN
npm run deploy
# equivalent:
#   ./scripts/deploy.sh
#   npx wrangler deploy --config wrangler.jsonc
```

Wrangler builds the Docker image, pushes it to the Cloudflare registry, uploads
the Worker, and rolls out container instances. First deploy is slowest.

Confirm:

```bash
curl -i https://charterapp.dev/health
curl -i https://charterapp.dev/
```

Useful:

```bash
npm run cf:whoami
npm run cf:containers
npm run cf:tail
```

---

## Custom domain

`wrangler.jsonc` registers:

- `charterapp.dev` (`custom_domain: true`)
- `www.charterapp.dev` (`custom_domain: true`)

The zone must be on the same Cloudflare account. DNS is managed when the custom
domain route is accepted. Container env `SITE_ORIGIN` defaults to
`https://charterapp.dev` (also set via Wrangler `vars`).

---

## Secrets / tokens

| Variable | Where | Purpose |
| --- | --- | --- |
| `CLOUDFLARE_API_TOKEN` | GitHub Actions secret / shell env | Non-interactive `wrangler deploy` |
| `CLOUDFLARE_ACCOUNT_ID` | GitHub Actions secret / shell env | Account selection for CI and Wrangler |
| `SITE_ORIGIN` | Container env / `wrangler.jsonc` `vars` | Absolute OG/canonical URLs |

Use `.env.example` as a checklist. Prefer `wrangler login` locally. Never commit
`.dev.vars`, `.env`, or API tokens.

---

## Troubleshooting

| Symptom | Check |
| --- | --- |
| `deploy --dry-run` seems stuck | It is building the Docker image; use `npm run cf:verify` instead |
| Deploy fails: Docker missing | Start Docker; Dockerfile image builds need a local engine |
| `wrangler whoami` fails | Expected without login; verify with `npm run cf:verify`, auth only for deploy |
| 502 from Worker | Cold start; Containers dashboard logs; `/health` in the image |
| Unstyled HTML locally | `topcoat asset bundle` then restart so `AssetBundle::load` finds `assets/` |
| Rust edition errors | rustc 1.99+ for Topcoat 0.10 (site `rust-toolchain.toml`) |
| Custom domain error | Zone on account; `charterapp.dev` routes in `wrangler.jsonc` |
| Accidental app workspace build | Do not add this package to root `Cargo.toml` members |

---

## Reference

- [Cloudflare Containers](https://developers.cloudflare.com/containers/)
- [Wrangler configuration](https://developers.cloudflare.com/containers/configuration/wrangler/)
- [Topcoat](https://docs.rs/topcoat/latest/topcoat/)
