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

The release workflow refuses a tag that doesn't match the manifest, that doesn't point at a
commit on `main`, or whose commit has no successful CI run. Bump first, tag second.

Prereleases work the same way: a tag with a suffix (`v1.2.0-rc.1`) is marked as a prerelease
and does **not** move the `latest`, `1.2`, or `1` image tags. Use one to rehearse the pipeline.

## Main-branch snapshots

Every push to `main` also runs `.github/workflows/main-artifacts.yml`:

- Linux x86_64 / aarch64 (static musl) and macOS aarch64 binaries as GitHub Actions
  artifacts (`retention-days: 7`)
- A multi-arch GHCR image tagged only as `ghcr.io/snaapi/charter:sha-<full-commit-sha>`

These are unsigned engineering snapshots. Tagged releases remain the signed, versioned
channel. A daily schedule deletes Actions artifacts and `sha-*` GHCR package versions
older than 7 days; semver / `latest` tags from releases are never touched.

## What gets published where

| | GitHub (`origin`) | Codeberg (`public`) |
| --- | --- | --- |
| Linux x86_64 / aarch64 (static musl) | yes | yes |
| macOS aarch64 / x86_64 | yes | — |
| Windows | placeholder, out of scope | — |
| Container image (`ghcr.io/snaapi/charter`, amd64 + arm64) | yes | — |
| Per-target CycloneDX SBOM (`.cdx.json`) | yes | yes (linux only) |
| Image CycloneDX SBOM (`charter-image.cdx.json`) | yes | — |
| `SHA256SUMS` | yes | yes |
| Cosign signatures + SLSA provenance + SBOM attestations | yes | — |

GitHub is the authoritative release. Codeberg gets a linux-binary mirror because it has no
container registry, no macOS runner, and isn't an OIDC issuer Sigstore trusts.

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

gh attestation verify charter-1.2.0-x86_64-unknown-linux-musl.tar.gz --repo snaapi/charter
```

Signing publishes a public entry to the Rekor transparency log. That entry records the
repository, workflow path, and tag — metadata only, never artifact contents.

## Reproducing a release build locally

```sh
just dist x86_64-unknown-linux-musl        # needs cargo-zigbuild, zig, cargo-auditable
just sbom x86_64-unknown-linux-musl        # needs cargo-cyclonedx
just dist-stage x86_64-unknown-linux-musl amd64
just docker-build
```

`dist-stage` names the binary by Docker's architecture (`amd64`/`arm64`) because that is what
the `Dockerfile` resolves through `TARGETARCH`, not the Rust target triple. Use
`aarch64-unknown-linux-musl` / `arm64` on an Apple Silicon machine, or `just docker-build` will
not find a binary for the arch it is building.

## Toolchain pinning

Rust 1.98.0 is pinned by hand in four places, with no single source of truth:
`.github/workflows/ci.yml`, `.github/workflows/release.yml`, `.forgejo/workflows/ci.yml`, and
`.forgejo/workflows/release.yml`. Bump them together. The `Dockerfile` compiles nothing, so it
has no toolchain to pin.
