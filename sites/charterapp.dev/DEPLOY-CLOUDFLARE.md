# Deploy charterapp.dev to Cloudflare Containers

Production domain: https://charterapp.dev

The package lives at `sites/charterapp.dev/` in the monorepo (this directory).
From the charter repo root you can also run `just site-verify` and
`just site-deploy`.

A Cloudflare Worker sits at the edge and proxies to a Cloudflare Container that
runs the Topcoat (Rust) site. Local Topcoat development doesn't need Docker, but
deploying the container image does.

---

## What runs where

| Concern | Runtime | Notes |
| --- | --- | --- |
| Marketing + docs HTML | Container (`charter-site`, port 8080) | Topcoat SSR |
| Health probe | Container `GET /health` | Worker readiness |
| `GET /install.sh` | Worker only (`worker/src/install-sh.ts`) | Never proxied to the Rust container |
| Public edge / routing | Worker (`worker/src/index.ts`) | Durable Object + Containers |
| Hashed CSS/fonts/images | `topcoat asset bundle` in image | Next to the binary |
| Custom domain | Wrangler `routes` → `charterapp.dev` | Same Cloudflare account/zone |

---

## Prerequisites

1. A Cloudflare account with both Workers and Containers enabled.
2. Docker (or a compatible engine), which `wrangler deploy` uses to build the image.
3. Rust 1.99+, pinned by this package's `rust-toolchain.toml`. Topcoat 0.12 needs edition 2024.
4. Node 22+ for Wrangler.
5. Auth, one of the following. Never commit tokens.
   - `npm run cf:login`, which runs `npx wrangler login`
   - `CLOUDFLARE_API_TOKEN`, plus `CLOUDFLARE_ACCOUNT_ID` if you need it

On snaapi/charter, the GitHub Actions deploy reads the repository secrets
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` (see
[`.github/workflows/site-deploy.yml`](../../.github/workflows/site-deploy.yml)).
These secrets exist only for the site. They are separate from the R2, Homebrew
and macOS signing secrets that app releases use.

---

## Package layout

```
sites/charterapp.dev/
  src/                  Topcoat app (pages, layout, docs)
  assets/               CSS, brand, fonts, favicons, OG
  content/docs/         Docs markdown (article source)
  content/CHANGELOG.md  Copied from repo-root CHANGELOG.md before image build
  Dockerfile            linux/amd64 image for Containers
  worker/src/index.ts      Worker: `/install.sh` + Container proxy
  worker/src/install-sh.ts Shell text for GET /install.sh (curl|sh)
  wrangler.jsonc           containers + durable_objects + custom domain
  scripts/deploy.sh              Deploy wrapper
  scripts/verify-deploy.sh       Fast local verify (no auth)
  scripts/verify-container-image.sh  Optional full Docker build

# monorepo root (not under this package):
.github/workflows/site.yml                  PR/push verify (build + cf:verify)
.github/workflows/site-deploy.yml           Auto-deploy on main when sites/** changes
.github/workflows/site-preview.yml          PR Worker Preview + Preview URL comment
.github/workflows/site-preview-cleanup.yml  Delete Preview when PR is merged/closed
```

`mockup/` and `mockup/design-source/` are design references and are not shipped.
The Docker and Wrangler build context is this directory, not the monorepo root.
Run `scripts/sync-changelog.sh` (or `just site-sync-changelog`) before
`wrangler deploy` / `wrangler preview` / `docker build` so `content/CHANGELOG.md`
is present in that context. GitHub Actions site workflows do this automatically.

---

## Local development

From the monorepo root:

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

Open http://127.0.0.1:8080, or whichever port Topcoat prints.

Install the matching CLI once with `cargo install topcoat-cli@0.12.0 --locked`.

---

## Verify deploy config (no secrets)

This check bundles the Worker and validates its bindings. It doesn't build the
container image, so it finishes quickly.

```bash
# from monorepo root:
just site-verify

# or from this directory:
npm install
npm run cf:verify
# equivalent: ./scripts/verify-deploy.sh
```

Under the hood it runs `wrangler deploy --dry-run --containers-rollout none`.

Don't use plain `wrangler deploy --dry-run` for a quick check. Wrangler still
runs a full Docker build of `./Dockerfile`, which compiles Rust inside the image
and can take many minutes. An automated run with a 30–60s timeout will look
hung, especially when its output is piped to `tail`.

There is also a slow check that builds the image. It needs Docker but no
Cloudflare auth:

```bash
npm run cf:verify:image
```

---

## Deploy

### Continuous deploy (GitHub Actions)

Pushes to `main` that touch `sites/charterapp.dev/**`, and manual
`workflow_dispatch` runs, trigger
[`.github/workflows/site-deploy.yml`](../../.github/workflows/site-deploy.yml).
The workflow uses Wrangler to deploy the Worker and the container image from
this package directory.

### PR previews (GitHub Actions)

Pull requests that touch `sites/charterapp.dev/**` trigger
[`.github/workflows/site-preview.yml`](../../.github/workflows/site-preview.yml).
It runs `wrangler preview --name pr-<number>` and posts the Preview URL on the
PR. When any PR is merged or closed,
[`.github/workflows/site-preview-cleanup.yml`](../../.github/workflows/site-preview-cleanup.yml)
deletes Preview `pr-<number>` (no paths filter, so cleanup is not skipped).
Fork PRs are skipped so the Cloudflare secrets are not exposed.

Needs Wrangler 4.135+ (`package.json` pins a newer release) and a `previews`
block in `wrangler.jsonc`. Containers and Durable Objects are isolated per
Preview. Uses the same GitHub Actions secrets as production deploy.

### GitHub Actions secrets

Both deploy and preview need two Actions secrets on snaapi/charter, set once:

| Secret | Purpose |
| --- | --- |
| `CLOUDFLARE_API_TOKEN` | Non-interactive `wrangler deploy` / `wrangler preview` |
| `CLOUDFLARE_ACCOUNT_ID` | Account selection for the action |

To create the token, follow the steps in
[Create the Cloudflare Account API token](#create-the-cloudflare-account-api-token)
below. It has to be an Account API token. A Global API Key or a User API Token
from My Profile → API Tokens won't work.

### Create the Cloudflare Account API token

Use an [Account API token](https://developers.cloudflare.com/fundamentals/api/get-started/account-owned-tokens/),
which acts as a service principal for CI. Creating one requires the API Token
Provisioning or Super Administrator role on the account.

The current Account API Tokens UI grants access through permission policies.
Each policy is a scope plus permission groups or roles. It no longer shows the
older "Account → Workers Scripts → Edit" table of rows. See
[Workers roles and permissions](https://developers.cloudflare.com/workers/authorization/).

#### Old labels and what the dashboard shows now

| Older docs / User token builder | Account API Tokens UI (policies) |
| --- | --- |
| Account → Workers Scripts → **Edit** | **Editor** on Worker(s) (Developer Platform → Workers). Needed to deploy/edit script `charterapp`. |
| Account → Containers → Edit / Write | **Workers Containers Write** (and **Read** if listed). Image push + container rollout. |
| Zone → Workers Routes → Edit | **Workers Routes Write** on zone/domain `charterapp.dev`. |
| Account → Account Settings → Read | Often absent here. Copy the **Account ID** from the Workers dashboard sidebar instead (below). |

Workers Containers Write alone is not enough. One site deploy has already
failed this way. After the Docker build it stopped with
`No access to the specified service` on `/workers/services/charterapp`. That
error means the token couldn't edit or deploy the Worker script, even though
its Containers permissions looked fine.

#### 1. Open Account API Tokens (not User API Tokens)

1. Log in to the [Cloudflare dashboard](https://dash.cloudflare.com/) and select
   the account that owns Worker `charterapp` and zone `charterapp.dev`.
2. Go to **Manage Account** → **Account API Tokens**.
3. Don't use My Profile → API Tokens, which creates user tokens, and don't use
   a Global API Key.

#### 2. Create or edit the token

1. Click **Create Token**, or open an existing token such as **Charter Site**.
2. Give it a clear name, such as `Charter Site` or `charter-site-deploy`.
3. Under **Permission policies**, click **Add policy** or edit an existing
   policy. You pick a scope (a specific Worker, a domain or zone, or the
   entire account or product), then turn on permissions under categories like
   **Developer Platform** and **DNS & Zones**.

#### 3. Recommended policies for `wrangler deploy`

The token needs Worker script deploy access and Containers write access.
Add policies like these, or merge them into existing ones.

**Policy A: Worker `charterapp` (+ Containers)**

1. Scope: the specific Worker `charterapp`, which is the preferred option. If
   the Workers list also shows a Containers helper such as `proxy`, include
   that Worker too. You can instead scope **Editor** to the Workers product or
   the entire account, if you're fine with the token reaching every Worker.
2. Under **Developer Platform** (or the Workers permission picker), grant
   **Editor** for that Worker scope.
   - Per the Cloudflare docs, `wrangler deploy` on an existing Worker needs
     **Editor** on that Worker, or Editor at the Workers product scope.
   - Editor replaces the legacy **Workers Scripts Edit** permission.
   - If the UI still lists a legacy group instead of roles, turn on
     **Workers Scripts Write** (the deploy-script write permission) under
     Developer Platform. The token has to have Worker script access.
3. Also turn on **Workers Containers Write**, and **Workers Containers Read**
   if the UI shows a separate Read toggle. `Workers Containers Write` is the
   Containers API permission name, and it covers image pushes and container
   application updates.

**Policy B: domain / zone `charterapp.dev` (routes + custom domain)**

1. Scope: the domain or zone `charterapp.dev`. A specific zone is enough.
   "All zones" also works but grants more than the deploy needs.
2. Turn on **Workers Routes Write**.
3. Per the Cloudflare docs, changing routes or custom domains during a deploy
   needs Worker **Editor** and **Workers Routes Write** on each affected zone.

Some tokens already carry extras such as **CF Agents Write** or
**Workers Observability Write**. The site deploy doesn't need them. Keep them
only if other tools use them.

#### 4. Save and copy the token once

1. Review the policy list on the token summary. The scopes should mention
   `charterapp`, `charterapp.dev` or both. The permissions should include
   Worker **Editor** (or script write), **Workers Containers Write** and
   **Workers Routes Write**.
2. Create or save the token, then copy it right away. Cloudflare shows it only
   once.
3. Don't paste it into chat, commits or issues.

#### 5. Set GitHub secret `CLOUDFLARE_API_TOKEN`

1. Open snaapi/charter → **Settings** → **Secrets and variables** →
   **Actions**.
2. Create or update `CLOUDFLARE_API_TOKEN` with the value you copied.
3. Save. Never commit the token.

#### 6. Set GitHub secret `CLOUDFLARE_ACCOUNT_ID`

The Account API Tokens policy UI may not offer "Account Settings → Read", so
get the ID from the dashboard instead:

1. Cloudflare dashboard → **Workers & Pages** (Workers overview).
2. Copy the **Account ID** from the right sidebar.

Or run `npx wrangler whoami` locally, after logging in or with the token in your
environment.

Then create or update `CLOUDFLARE_ACCOUNT_ID` on the same GitHub Actions secrets
page.

#### 7. Re-run Site deploy

1. GitHub → snaapi/charter → **Actions** → **Site deploy**.
2. Open the failed run and click **Re-run jobs**, or click **Run workflow**
   (`workflow_dispatch`) on `main`.
3. Watch the **Cloudflare Containers** job through the Deploy Worker + Container
   step.

#### 8. Confirm success

```bash
curl -i https://charterapp.dev/health
```

Expect HTTP 200. Then check the home page with `curl -i https://charterapp.dev/`.

#### 9. Known failures after the Docker build

**A. Worker script (Editor missing)**

```text
A request to the Cloudflare API (/accounts/.../workers/services/charterapp) failed.
No access to the specified service.
```

The secrets are set, but the token can't edit or deploy Worker `charterapp`.
Open the Account API token, edit its policies and grant **Editor** (or Workers
Scripts Write) on Worker `charterapp`, in addition to the Containers
permissions. If you rotated the token, update `CLOUDFLARE_API_TOKEN`. Then
re-run **Site deploy**.

**B. Containers API (`/containers/me`)**

```text
A request to the Cloudflare API (/accounts/.../containers/me) failed.
```

This error often comes with little or no body. The "Edit Cloudflare Workers"
token template isn't enough. Wrangler needs an explicit **Workers Containers
Write** permission on the Account API token, plus Read if the UI lists it.
With Worker Editor alone, the deploy still fails here, after the image builds
and the script uploads. Add Containers Write, update the GitHub secret and
re-run **Site deploy**.

Don't skip the deploy, and don't switch to a Global API Key. If Containers
Write is already granted and `/containers/me` still returns 403, check that the
account is on Workers Paid. Containers aren't available on the Free plan, and
Wrangler can report that as an opaque auth error.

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
the Worker and rolls out container instances. The first deploy is the slowest.

To confirm:

```bash
curl -i https://charterapp.dev/health
curl -i https://charterapp.dev/
```

Other useful commands:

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

The zone must be on the same Cloudflare account. Cloudflare manages DNS once it
accepts the custom domain route. The container's `SITE_ORIGIN` defaults to
`https://charterapp.dev` and is also set through Wrangler `vars`.

---

## Secrets / tokens

| Variable | Where | Purpose |
| --- | --- | --- |
| `CLOUDFLARE_API_TOKEN` | GitHub Actions secret / shell env | Non-interactive `wrangler deploy` |
| `CLOUDFLARE_ACCOUNT_ID` | GitHub Actions secret / shell env | Account selection for CI and Wrangler |
| `SITE_ORIGIN` | Container env / `wrangler.jsonc` `vars` | Absolute OG/canonical URLs |

Use `.env.example` as a checklist, and prefer `wrangler login` locally. Never
commit `.dev.vars`, `.env` or API tokens.

---

## Troubleshooting

| Symptom | Check |
| --- | --- |
| `deploy --dry-run` seems stuck | It is building the Docker image. Use `npm run cf:verify` instead. |
| Deploy fails: Docker missing | Start Docker. Building the Dockerfile image needs a local engine. |
| `No access to the specified service` (Worker `charterapp`) | The secrets exist and the token has Containers/Routes, but it lacks **Editor** (Worker script deploy) on `charterapp`. Follow [Create the Cloudflare Account API token](#create-the-cloudflare-account-api-token), update `CLOUDFLARE_API_TOKEN` and re-run **Site deploy**. Don't use a Global API Key or skip the deploy. |
| `/accounts/.../containers/me` failed (after Docker + Worker upload) | The token lacks **Workers Containers Write**, which Workers-only templates leave out. Add Containers Write/Read, update `CLOUDFLARE_API_TOKEN` and re-run. If it's already granted, check for Workers Paid. Free accounts get an opaque 403 from this endpoint. |
| `wrangler whoami` fails | Expected without login. `npm run cf:verify` works without auth, which only deploy needs. |
| 502 from Worker | Usually a cold start. Check the Containers dashboard logs and `/health` in the image. |
| Unstyled HTML locally | Run `topcoat asset bundle`, then restart so `AssetBundle::load` finds `assets/`. |
| Rust edition errors | Topcoat 0.12 needs rustc 1.99+ (see the site's `rust-toolchain.toml`). |
| Custom domain error | Check that the zone is on the account and the `charterapp.dev` routes are in `wrangler.jsonc`. |
| Accidental app workspace build | Don't add this package to the root `Cargo.toml` members. |

---

## Reference

- [Cloudflare Containers](https://developers.cloudflare.com/containers/)
- [Wrangler configuration](https://developers.cloudflare.com/containers/configuration/wrangler/)
- [Topcoat](https://docs.rs/topcoat/latest/topcoat/)
