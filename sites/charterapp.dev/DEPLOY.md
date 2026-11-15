# Deploy charterapp.dev on Laravel Cloud

Production domain: https://charterapp.dev

The site is the Topcoat app in this directory (`sites/charterapp.dev`). Laravel
Cloud already deploys it from `main`, with this directory as the application
root. A push to `main` that Cloud is set to follow starts a build. GitHub
Actions does not deploy the site.

Rust on Cloud: [Runtimes](https://laravel.com/cloud/docs/runtimes#rust) and the
[Rust deploy guide](https://laravel.com/cloud/docs/deploy-guides/rust).

## What has to be set in the environment

Cloud remembers the build and start commands from when the environment was
created. Creating the app does not pick up later edits in git. In the
environment settings, set:

| Setting | Value |
| --- | --- |
| Root directory | `sites/charterapp.dev` |
| Build command | `bash scripts/cloud-build.sh` |
| Start command | `charter-site` |
| `HOST` | Leave unset |
| `PORT` | Leave unset. Cloud sets it (3000 unless you changed it). |
| `SITE_ORIGIN` | `https://charterapp.dev` |

`scripts/cloud-build.sh` compiles the release binary, installs Topcoat CLI
0.12.0 (the same release as the `topcoat` crate), and writes the asset bundle.
Cloud sets `CARGO_TARGET_DIR` outside this directory, often `/tmp/cargo-target`,
so the bundle is written there. The script copies it to `dist/assets`. Cloud
then copies `charter-site` to `/var/www/bin` and does not keep that cargo
target directory in the running image. The process loads `dist/assets` from
this directory, which is the runtime working directory.

The pre-filled build command, `cargo build --release`, is not enough. Without
the bundle the process exits before it listens, and the deployment fails its
startup check.

Do not set `HOST=0.0.0.0`. Cloud's proxy and health checks connect over IPv6.
The binary binds `::` when `HOST` is unset, which also accepts IPv4. Binding
`0.0.0.0` or `127.0.0.1` makes the deployment succeed and then serve no traffic.

Build commands must finish within 15 minutes. Cloud caches crates between
builds of the same environment. `Cargo.lock` is committed so that cache can
reuse compiled dependencies.

## Health check

`GET /health` returns `200` with body `ok`. It does not call any other service.

Under Settings, Deployments, Health checks, set the startup and readiness
endpoints to `/health`. Leave the port empty so Cloud requests that path
through its proxy on port 8080, which forwards to `PORT`.

The default check is only a TCP connection. Pointing it at `/health` keeps a
release that cannot serve pages from going live.

## Domains

Add `charterapp.dev` and `www.charterapp.dev` on the environment's domains
page. Publish the DNS records Cloud shows at the DNS host for the zone.
[Domains](https://laravel.com/cloud/docs/domains) describes verification.

This hostname used to be a Cloudflare Worker route in front of a container.
Remove that route when the DNS records point at Cloud, or the Worker keeps the
name and Cloud never sees the request. Downloads stay on
`https://downloads.charterapp.dev`. That host is separate from this app.

## Installer

`GET /install.sh` is served by `charter-site` from `src/install.sh.in`. The
default CDN is `https://downloads.charterapp.dev`. Set `DOWNLOADS_BASE_URL` to
another `https` origin (no path) to override it. An invalid value is ignored.

```sh
curl -fsSL https://charterapp.dev/install.sh | sh
```

## Environment variables

| Variable | Set on Cloud? | Purpose |
| --- | --- | --- |
| `HOST` | No | Bind address. Unset means `::`. |
| `PORT` | No | Cloud sets this. Unset locally means `8080`. |
| `SITE_ORIGIN` | Yes | Absolute canonical and Open Graph URLs. |
| `DOWNLOADS_BASE_URL` | Only to override | Default CDN written into `/install.sh`. |

## Local development

From the monorepo root:

```bash
just site-dev
just site-build
just site-verify
```

`just site-dev` runs Topcoat's dev server. `just site-build` runs the same
`scripts/cloud-build.sh` Cloud runs. `just site-verify` formats, lints, and
tests this package. It does not deploy.

Open http://127.0.0.1:8080. `topcoat dev` may print a different port when
`PORT` is already set.

Install the matching CLI once with `cargo install topcoat-cli@0.12.0 --locked`.

## Pull requests

Cloud can build a preview environment for each pull request. Turn that on for
this application if you want a URL per PR. See
[Preview environments](https://laravel.com/cloud/docs/preview-environments).
The production environment should keep tracking `main`.

## If a deploy fails

| What you see | What to check |
| --- | --- |
| Startup check could not connect | `HOST` is unset, the start command is `charter-site`, and the build command is `bash scripts/cloud-build.sh`. |
| Log says no asset bundle | The build command did not run `scripts/cloud-build.sh`, or it failed before `dist/assets` was copied. |
| `cloud-build: asset bundle missing at ...` | `topcoat asset bundle --release` did not write `release/assets` under `CARGO_TARGET_DIR` when Cloud sets it, or under `target/` when that variable is unset. |
| Build exceeds 15 minutes | Retry once so the crate cache is warm. The site package is the only crate this command builds. |
| Pages load and `/install.sh` 404s | The running binary is older than the route. Deploy the commit that adds it. |
| Custom domain still shows the old site | The Cloudflare Worker route for `charterapp.dev` is still attached. Remove it after Cloud's DNS check passes. |
