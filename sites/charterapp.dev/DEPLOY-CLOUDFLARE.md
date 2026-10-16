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
| `GET /install.sh` | **Worker only** (`worker/src/install-sh.ts`) | Does **not** proxy to the Rust container |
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
  worker/src/index.ts      Worker: `/install.sh` + Container proxy
  worker/src/install-sh.ts Shell text for GET /install.sh (curl|sh)
  wrangler.jsonc           containers + durable_objects + custom domain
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

One-time GitHub setup on **snaapi/charter** needs two Actions secrets:

| Secret | Purpose |
| --- | --- |
| `CLOUDFLARE_API_TOKEN` | Non-interactive `wrangler deploy` |
| `CLOUDFLARE_ACCOUNT_ID` | Account selection for the action |

Follow **[Create the Cloudflare Account API token](#create-the-cloudflare-account-api-token)**
below (click-by-click). Do **not** use a Global API Key or a User API Token from
My Profile → API Tokens — use an **Account API token**.

### Create the Cloudflare Account API token

Use an [Account API token](https://developers.cloudflare.com/fundamentals/api/get-started/account-owned-tokens/)
(service principal for CI). You need **API Token Provisioning** or **Super
Administrator** on the account.

Today’s **Account API Tokens** UI grants access with **permission
policies** (scope + permission groups / roles), not the older
“Account → Workers Scripts → Edit” row table. See
[Workers roles and permissions](https://developers.cloudflare.com/workers/authorization/).

#### Old labels → what the dashboard shows now

| Older docs / User token builder | Account API Tokens UI (policies) |
| --- | --- |
| Account → Workers Scripts → **Edit** | **Editor** on Worker(s) (Developer Platform → Workers). Needed to deploy/edit script `charterapp`. |
| Account → Containers → Edit / Write | **Workers Containers Write** (and **Read** if listed). Image push + container rollout. |
| Zone → Workers Routes → Edit | **Workers Routes Write** on zone/domain `charterapp.dev`. |
| Account → Account Settings → Read | Often absent here — copy **Account ID** from the Workers dashboard sidebar instead (below). |

**Workers Containers Write alone is not enough.** Site deploy already failed
after Docker build with `No access to the specified service` on
`/workers/services/charterapp` — that means the token could not
**edit/deploy the Worker script**, even if Containers permissions look fine.

#### 1. Open Account API Tokens (not User API Tokens)

1. Log in to the [Cloudflare dashboard](https://dash.cloudflare.com/) and select
   the account that owns Worker `charterapp` and zone `charterapp.dev`.
2. Go to **Manage Account** → **Account API Tokens**.
3. Do **not** use My Profile → API Tokens (user tokens). Do **not** use a
   Global API Key.

#### 2. Create or edit the token

1. **Create Token**, or open an existing token (e.g. **Charter Site**).
2. Give it a clear name such as `Charter Site` / `charter-site-deploy`.
3. Under **Permission policies**, use **Add policy** (or edit an existing
   policy). You will pick a **scope** (specific Worker, domain/zone, or
   entire account/product) and then enable permissions under categories like
   **Developer Platform**, **DNS & Zones**, etc.

#### 3. Recommended policies for `wrangler deploy`

You need **both** Worker script deploy access **and** Containers write.
Add (or merge into) policies like these:

**Policy A — Worker `charterapp` (+ Containers)**

1. Scope: specific Worker **`charterapp`** (preferred). If the Workers list
   also shows a Containers helper such as **`proxy`**, include that Worker
   too — or scope **Editor** at the Workers product / Entire Account level
   if you accept the wider blast radius.
2. Under **Developer Platform** (or the Workers permission picker), grant
   **Editor** for that Worker scope.
   - Cloudflare docs: `wrangler deploy` on an existing Worker needs
     **Editor** on that Worker (or Editor at the Workers product scope).
   - This is the modern replacement for legacy **Workers Scripts Edit**.
   - If the UI still lists a legacy group instead of roles, enable
     **Workers Scripts Write** / the deploy-script write permission under
     Developer Platform — do not skip Worker script access.
3. Also enable **Workers Containers Write** (and **Workers Containers
   Read** if the UI shows a separate Read toggle). These cover image push
   and container application updates (`Workers Containers Write` is the
   Containers API permission name).

**Policy B — Domain / zone `charterapp.dev` (routes + custom domain)**

1. Scope: domain/zone **`charterapp.dev`** (specific zone is fine; “All
   zones” also works but is broader).
2. Enable **Workers Routes Write**.
3. Cloudflare docs: changing routes or custom domains during deploy needs
   Worker **Editor** **plus** **Workers Routes Write** on each affected
   zone.

Optional extras already visible on some tokens (**CF Agents Write**,
**Workers Observability Write**, etc.) are not required for Site deploy;
leave them only if you want them for other tools.

#### 4. Save and copy the token once

1. Review the policy list on the token summary (scopes should mention
   `charterapp` and/or `charterapp.dev`, and permissions should include
   Worker **Editor** / script write **and** **Workers Containers Write**
   **and** **Workers Routes Write**).
2. Create / save → **copy the token immediately** (shown once).
3. Do not paste it into chat, commits, or issues.

#### 5. Set GitHub secret `CLOUDFLARE_API_TOKEN`

1. Open **snaapi/charter** → **Settings** → **Secrets and variables** →
   **Actions**.
2. Create or update **`CLOUDFLARE_API_TOKEN`** with the value you copied.
3. Save. Never commit the token.

#### 6. Set GitHub secret `CLOUDFLARE_ACCOUNT_ID`

The Account API Tokens policy UI may not offer “Account Settings → Read”.
Get the id from the dashboard instead:

1. Cloudflare dashboard → **Workers & Pages** (Workers overview).
2. Copy **Account ID** from the right sidebar.

Or locally: `npx wrangler whoami` (after login / with the token in env).

Then create or update **`CLOUDFLARE_ACCOUNT_ID`** under the same GitHub
Actions secrets page.

#### 7. Re-run Site deploy

1. GitHub → **snaapi/charter** → **Actions** → **Site deploy**.
2. Open the failed run → **Re-run jobs**, **or** **Run workflow**
   (`workflow_dispatch`) on `main`.
3. Watch **Cloudflare Containers** through Deploy Worker + Container.

#### 8. Confirm success

```bash
curl -i https://charterapp.dev/health
```

Expect HTTP 200. Also smoke `curl -i https://charterapp.dev/`.

#### 9. Known failures after Docker build

**A — Worker script (Editor missing)**

```text
A request to the Cloudflare API (/accounts/.../workers/services/charterapp) failed.
No access to the specified service.
```

Secrets are present, but the token cannot **edit/deploy Worker `charterapp`**.
Open the Account API token → edit policies → grant **Editor** (or Workers
Scripts Write) on Worker **`charterapp`**, not only Containers. Update
`CLOUDFLARE_API_TOKEN` if you rotated it, then re-run **Site deploy**.

**B — Containers API (`/containers/me`)**

```text
A request to the Cloudflare API (/accounts/.../containers/me) failed.
```

(often with little or no body). The “Edit Cloudflare Workers” token template
is **not** enough — Wrangler needs an explicit **Containers** /
**Workers Containers Write** (and Read if listed) permission on the Account
API token. Worker Editor alone still fails here after the image builds and the
script uploads. Add Containers Write, update the GitHub secret, re-run
**Site deploy**.

Do not skip deploy and do not use a Global API Key. If Containers Write is
already granted and `/containers/me` still 403s, confirm the account is on
**Workers Paid** (Containers are not available on Free; Wrangler can report
that as an opaque auth error).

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
| `No access to the specified service` (Worker `charterapp`) | Secrets exist; token has Containers/Routes but lacks **Editor** (Worker script deploy) on `charterapp`. Follow [Create the Cloudflare Account API token](#create-the-cloudflare-account-api-token), update `CLOUDFLARE_API_TOKEN`, re-run **Site deploy**. Do not use a Global API Key or skip deploy. |
| `/accounts/.../containers/me` failed (after Docker + Worker upload) | Token lacks **Workers Containers Write** (Workers-only templates omit it). Add Containers Write/Read, update `CLOUDFLARE_API_TOKEN`, re-run. If already granted, check Workers Paid — Free accounts 403 this endpoint opaquely. |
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
