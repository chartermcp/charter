# Releasing charter

Releases are cut by pushing a `vX.Y.Z` tag. Everything else is automated.

## Cutting a release

```sh
just release-prep 1.2.0     # bumps [workspace.package] version; needs cargo-edit
git commit -am 'Release 1.2.0' --signoff
# open a PR, get it reviewed, merge to main
git checkout main && git pull
git tag -s v1.2.0 && git push origin v1.2.0
```

The version lives in exactly one place — `[workspace.package] version` in the root
`Cargo.toml`. Every crate inherits it with `version.workspace = true`, so `release-prep`
touches one line and `charter --version` can never disagree with the tag.

The tag must start with `v`. A bare `1.2.0` tag starts the workflow only so the guard can fail
it with instructions; R2 paths, the Homebrew cask URL and `latest.json` all expect `v1.2.0`.

Push the tag from git rather than creating a release in the GitHub UI. The workflow creates
the GitHub Release itself. If one already exists for the tag, GoReleaser replaces its body
with the `CHANGELOG.md` section.

The release workflow refuses a tag that doesn't match the manifest, that doesn't point at a
commit on `main`, or whose code has no successful CI run. CI skips site-only pushes, so the
guard checks the newest commit at or before the tag that touches something outside `sites/`
and the two site workflows. Bump first, tag second.

Re-running a failed Release workflow always uses the workflow YAML from the **tag commit**.
A fix that lands on `main` after the tag was cut is invisible to re-run — move the tag to a
commit that includes the fix (same `Cargo.toml` version is fine), wait for CI on that commit,
then `git push --force-with-lease origin vX.Y.Z`.

Prereleases work the same way: a tag with a suffix is marked as a prerelease on GitHub and
does **not** move the `latest`, `1.2`, or `1` image tags. Beyond that, the suffix picks a channel:

| Tag | GitHub Release | `latest.json` (`curl \| sh`) | Homebrew cask | Image tags |
| --- | --- | --- | --- | --- |
| `v1.2.0` | release | updated | updated | `1.2.0`, `1.2`, `1`, `latest` |
| `v1.2.0-alpha.N`, `v1.2.0-beta.N` | prerelease | updated | updated | `1.2.0-alpha.N` only |
| `v1.2.0-rc.N` (or any other suffix) | prerelease | untouched | untouched | `1.2.0-rc.N` only |

Alpha and beta builds are public: a plain `curl | sh` or `brew install` gets them. An rc
is a rehearsal and only reaches someone who pins it (`CHARTER_VERSION=1.2.0-rc.1`). The
guard job computes this as its `promote` output.

Every tag needs a `## [X.Y.Z]` section in `CHANGELOG.md`; the release job turns it into the
release body and fails if it is missing.

## Main-branch snapshots

Every push to `main` also runs `.github/workflows/main-artifacts.yml`:

- Linux x86_64 / aarch64 (static musl) and macOS aarch64 binaries as GitHub Actions
  artifacts (`retention-days: 7`)
- A multi-arch GHCR image tagged only as `ghcr.io/snaapi/charter:sha-<full-commit-sha>`

These are unsigned engineering snapshots. Tagged releases remain the signed, versioned
channel. A daily schedule deletes Actions artifacts and `sha-*` GHCR package versions
older than 7 days; semver / `latest` tags from releases are never touched.

## What gets published where

| | GitHub Releases | R2 (`downloads.charterapp.dev`) | GHCR | Homebrew tap |
| --- | --- | --- | --- | --- |
| Linux x86_64 / aarch64 (static musl) | yes | yes | — | cask URL |
| macOS aarch64 / x86_64 | yes | yes | — | cask URL |
| Windows | placeholder, out of scope | — | — | — |
| Container image (`ghcr.io/snaapi/charter`, amd64 + arm64) | — | — | yes | — |
| Per-target CycloneDX SBOM (`.cdx.json`) | yes | yes | — | — |
| Image CycloneDX SBOM (`charter-image.cdx.json`) | yes | yes | — | — |
| `SHA256SUMS` (+ cosign bundles) | yes | yes | — | sha256 in the cask |
| Cosign keyless signatures (`.cosign.bundle` / image sig) | yes | bundles mirrored | image | — |
| `latest.json` (stable, alpha and beta tags) | — | yes | — | — |

GoReleaser (`.goreleaser.yaml`) packs the tarballs, checksums, and GitHub
Release, and it renders the Homebrew cask without pushing it. Binaries are
still built with `cargo auditable` and
`[profile.release]` (`opt-level = "z"`, LTO, strip, `codegen-units = 1`): Linux
musl via `cargo zigbuild` on Ubuntu, macOS via `cargo build` on the Apple SDK.
The publish job does not compile again. macOS Developer ID signing and
Apple notarization are currently disabled; the macOS tarballs on R2 are
the unsigned binaries from the build runners. Cosign still signs the
archives and checksums.

GitHub Releases and GHCR remain authoritative for discovery and the container
image. The Homebrew cask fetches tarballs from `https://downloads.charterapp.dev`
(Cloudflare R2 custom domain), not from the GitHub release asset URL:

```text
https://downloads.charterapp.dev/vX.Y.Z/charter-X.Y.Z-<target>.tar.gz
```

The `release` job uploads that signed set (tarballs, `.cdx.json`, `SHA256SUMS`,
and every `*.cosign.bundle`) to `s3://<bucket>/vX.Y.Z/` via the AWS CLI
against the R2 S3 endpoint. Promoted tags (stable, alpha, beta) then refresh
`latest.json` last; it carries `"prerelease": true` for an alpha or beta. An rc
skips that object. The Homebrew cask is not updated in this step. There is no
Codeberg/Forgejo release mirror.

Object keys are the bucket root (`vX.Y.Z/…` and `latest.json`), never a folder
named after the bucket. `R2_ENDPOINT_URL` is the account host with no path
(`https://<accountid>.r2.cloudflarestorage.com`). `R2_BUCKET` is only the
bucket name (`charterdl`). The upload drops a path on the endpoint and any
slash suffix on the bucket, and it sends path-style S3 requests. An endpoint
that already ends in `/charterdl`, a bucket value of `charterdl/charterdl`, or
a virtual-hosted request stores `charterdl/vX.Y.Z/` inside the `charterdl`
bucket. `https://downloads.charterapp.dev/charterdl/latest.json` then succeeds
while `https://downloads.charterapp.dev/latest.json` 404s, and `curl | sh`
fails. After the upload the job requests the public URL and fails unless it
returns HTTP 200.

### `curl | sh` installer

```sh
curl -fsSL https://charterapp.dev/install.sh | sh
```

`GET /install.sh` is served by the marketing site
([`sites/charterapp.dev/src/install.sh.in`](../sites/charterapp.dev/src/install.sh.in)),
not from R2. The script fetches `https://downloads.charterapp.dev/latest.json`
and the matching tarball. Editing the installer means changing that file and
deploying the site (Laravel Cloud, from `main`). See
[`sites/charterapp.dev/DEPLOY.md`](../sites/charterapp.dev/DEPLOY.md).

`charter upgrade` reads that same `latest.json`. With no argument it installs
the published release when that version is newer than the running binary.
`charter upgrade 1.2.0` installs that version. Both choose the archive for the
current operating system and architecture and check `SHA256SUMS` before
replacing the binary. A Homebrew cask is left for `brew upgrade --cask charter`.

Old host `https://downloads.chartermcp.com/vX.Y.Z/…` should 301 to
`https://downloads.charterapp.dev/vX.Y.Z/…` (Cloudflare Redirect Rule;
configured outside this repo).

### Homebrew tap

GoReleaser writes `dist/homebrew/Casks/charter.rb` during the GitHub Release
and sets `skip_upload: true`, so that step does not touch the tap. The cask
stores `#{version}` where the release version was, which Homebrew fills in at
install time. The workflow substitutes that version and requests the concrete
URL before it commits the file. A promoted tag (stable, alpha, beta) pushes
to **`snaapi/homebrew-charter`** only after those URLs return HTTP 200. A
failed upload leaves the previous cask in place. An rc tag (`v1.2.0-rc.1`)
does not update the cask. Each platform `url` is the R2 object for that
target, with the archive's sha256.

```sh
brew install --cask snaapi/charter/charter
```

That is the same as tapping first:

```sh
brew tap snaapi/charter
brew install --cask charter
```

Homebrew 7.0.9 (8 October 2026) is the current release. 7.0.0 shipped on
13 September 2026. Cask downloads are still quarantined: `--no-quarantine` was
deprecated in 5.0.0, disabled in 5.1.0, and the leftover opt-out is gone.
7.0.0 also deprecates cask `preflight` and `postflight` blocks (removal
2027-12-11). macOS binaries are **not** Developer ID signed yet, so
Gatekeeper will warn on first launch until signing is re-enabled.

Create the tap token before you push a release tag. The release fails if an
R2 or Homebrew secret is missing. `GITHUB_TOKEN` cannot push to another
repository.

### Setting up the tap

1. Create `https://github.com/snaapi/homebrew-charter` with the default branch
   `main` and one initial commit. Use
   [homebrew-tap-README.md](homebrew-tap-README.md) as that repository's
   `README.md`. The release workflow clones that branch and commits
   `Casks/charter.rb` onto it after the public download URLs return HTTP 200.
2. Create a fine-grained personal access token:
   GitHub → Settings → Developer settings → Fine-grained tokens → Generate.
   Resource owner `snaapi`. Repository access: only `homebrew-charter`.
   Permissions: Contents **Read and write**.
3. On `snaapi/charter` → Settings → Secrets and variables → Actions, add
   repository secret `HOMEBREW_TAP_GITHUB_TOKEN` with that token.

### Setting up macOS signing

Signing is **currently disabled** in `.goreleaser.yaml` and the release
workflow. Keep this section for when it is turned back on: the publish job
would sign the two macOS binaries with a **Developer ID Application**
certificate, then notarize them with an **App Store Connect Team API key**.
Do not use a Developer ID Installer, Apple Development, or Mac App Distribution
certificate. Do not use an Individual API key: that path sends an issuer id,
and Individual keys reject that with HTTP 401.

Do this on a Mac. The private key is created there and never leaves except as
the `.p12` you put in Actions secrets. Do not commit the `.p12`, the `.p8`, or
the CSR.

1. The Apple Developer **Account Holder** enrolls the team (the Developer
   Program is required) and creates the certificate. Admins cannot create a
   Developer ID certificate.
2. On the Mac, open Keychain Access → Certificate Assistant → Request a
   Certificate From a Certificate Authority. Enter the Account Holder email,
   choose **Saved to disk**, check **Let me specify key pair information**, and
   choose **2048-bit RSA**. This writes a `.certSigningRequest` and keeps the
   private key in the login keychain.
3. In [Certificates, Identifiers & Profiles](https://developer.apple.com/account/resources/certificates/list),
   click **+**, choose **Developer ID Application**, upload the CSR, and
   download the `.cer`.
4. Double-click the `.cer`. In Keychain Access → login → **My Certificates**,
   the certificate must show a disclosure triangle and a private key under it.
   No private key means the CSR was created on a different Mac; start again on
   the Mac that has the key.
5. Select that certificate (the export includes its private key). File →
   Export Items → Personal Information Exchange (`.p12`). Set an export
   password. That password is `MACOS_SIGN_PASSWORD`.
6. In [App Store Connect → Users and Access → Integrations → App Store Connect API](https://appstoreconnect.apple.com/access/integrations/api),
   generate a **Team** key with the **Developer** role. Download
   `AuthKey_<KEYID>.p8` once; Apple will not offer it again. Copy the Key ID
   (10 characters, also in the filename) and the Issuer ID (the UUID above the
   key list).
7. Encode both files as a single line and store them as repository secrets on
   `snaapi/charter` (Settings → Secrets and variables → Actions):

```sh
base64 -i Certificates.p12 | tr -d '\n' | pbcopy          # secret MACOS_SIGN_P12
base64 -i AuthKey_KEYID.p8 | tr -d '\n' | pbcopy          # secret MACOS_NOTARY_KEY
```

| Secret | Value |
| --- | --- |
| `MACOS_SIGN_P12` | The one-line base64 of the `.p12` |
| `MACOS_SIGN_PASSWORD` | The password you set when exporting the `.p12` |
| `MACOS_NOTARY_KEY` | The one-line base64 of the `.p8` |
| `MACOS_NOTARY_KEY_ID` | The 10-character Key ID |
| `MACOS_NOTARY_ISSUER_ID` | The Issuer UUID |

Check the `.p12` locally before pasting it into GitHub. The subject must say
`Developer ID Application`:

```sh
openssl pkcs12 -in Certificates.p12 -nokeys -passin pass:'YOUR_EXPORT_PASSWORD' | openssl x509 -noout -subject
```

Delete the local `.p12`, `.p8`, and CSR after the secrets are saved. When
signing is re-enabled, restore the `notarize.macos` block in
`.goreleaser.yaml`, pass the five secrets into the release job, and require
them in the publish-secrets guard. A rejected notarization should fail the
job before the GitHub Release, the cask, or the R2 upload.

### Repository secrets

Configure these on **`snaapi/charter`** (Actions secrets). A tagged release
**fails** if any of the required ones are missing — there is no silent skip.

| Secret | Purpose |
| --- | --- |
| `R2_ACCESS_KEY_ID` | Cloudflare R2 API token access key id |
| `R2_SECRET_ACCESS_KEY` | R2 API token secret |
| `R2_ENDPOINT_URL` | Account endpoint only: `https://<accountid>.r2.cloudflarestorage.com` (no `/charterdl` path) |
| `R2_BUCKET` | Bucket name only (`charterdl`), not `charterdl/charterdl` |
| `HOMEBREW_TAP_GITHUB_TOKEN` | Contents write on `snaapi/homebrew-charter` only |
| `MACOS_SIGN_*` / `MACOS_NOTARY_*` | Unused while Apple signing is off; see [Setting up macOS signing](#setting-up-macos-signing) |

Token scope for the R2 key: Object Read & Write on that bucket only. Do not put
these secrets on Deno Deploy or in any other repository. The tap token stays
on the release job only.

Release binaries are built with `cargo auditable`, so the crate dependency list is embedded in
the binary itself and recoverable with `rust-audit-info` or `auditable2cdx` even without the
`.cdx.json` file.
Per-target SBOMs come from `cargo-cyclonedx` (crate graph only); the image SBOM comes from Syft
and additionally covers the distroless base layers.

The image is assembled by copying the already-built musl binaries into
`gcr.io/distroless/static-debian12:nonroot` — nothing compiles during the image build, so the
multi-arch manifest costs no QEMU emulation. There is one `Dockerfile`, and it works the same
way locally: stage a binary in `dist/` first, then build.

## Verifying what you downloaded

Artifacts are signed with Sigstore keyless signing, so there is no public key to distribute —
the signature is bound to this repository and workflow instead.

```sh
cosign verify-blob SHA256SUMS \
  --bundle SHA256SUMS.cosign.bundle \
  --certificate-identity-regexp '^https://github.com/snaapi/charter/\.github/workflows/release\.yml@' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com

sha256sum --check --ignore-missing SHA256SUMS

cosign verify ghcr.io/snaapi/charter:1.2.0 \
  --certificate-identity-regexp '^https://github.com/snaapi/charter/\.github/workflows/release\.yml@' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

Signing publishes a public entry to the Rekor transparency log. That entry records the
repository, workflow path, and tag — metadata only, never artifact contents.

GitHub Attestations (`gh attestation verify`, `actions/attest*`) are not used: the
feature is unavailable on the private snaapi org plan. Cosign + the shipped
`.cdx.json` files are the verify path.

## Reproducing a release build locally

```sh
just dist x86_64-unknown-linux-musl        # needs cargo-zigbuild, zig, cargo-auditable
just sbom x86_64-unknown-linux-musl        # needs cargo-cyclonedx
just dist-stage x86_64-unknown-linux-musl amd64
just docker-build
just release-check                         # goreleaser check; needs goreleaser
```

`just dist` is the same `cargo auditable zigbuild --release` command the release
workflow runs through `scripts/cargo-release-build`.

`dist-stage` names the binary by Docker's architecture (`amd64`/`arm64`) because that is what
the `Dockerfile` resolves through `TARGETARCH`, not the Rust target triple. Use
`aarch64-unknown-linux-musl` / `arm64` on an Apple Silicon machine, or `just docker-build` will
not find a binary for the arch it is building.

## Toolchain pinning

Rust 1.98.0 is pinned by hand in `rust-toolchain.toml`, `.github/workflows/ci.yml`,
`.github/workflows/release.yml`, and `.github/workflows/main-artifacts.yml`. Bump
them together. The `Dockerfile` compiles nothing, so it has no toolchain to pin.
