# charter task runner — https://github.com/casey/just
# Run `just` (no args) to list recipes. Recipes are the same locally and in CI.

image := env("CHARTER_IMAGE", "charter")

# Show available recipes.
default:
    @just --list

# --- binary -----------------------------------------------------------------

# Fast local charter into ~/.cargo/bin. Not the size-optimized release binary.
install:
    cargo install --path . --locked --profile fast

# Fast local charter-pro into ~/.cargo/bin.
install-pro:
    cargo install --path . --locked --profile fast --bin charter-pro --features pro

# Size-optimized charter into ~/.cargo/bin. Same profile CI ships.
install-release:
    cargo install --path . --locked

# Size-optimized charter-pro into ~/.cargo/bin.
install-pro-release:
    cargo install --path . --locked --bin charter-pro --features pro

# Fast local binary (target/fast/charter).
build:
    cargo build --locked --profile fast

# Size-optimized binary (target/release/charter). Same profile CI ships.
build-release:
    cargo build --release --locked

# Run the HTTP server locally (loads .env). Bring the db up first with `docker compose up -d`.
serve *args:
    cargo run --locked -- serve {{ args }}

# --- container --------------------------------------------------------------

# Build the image from binaries staged in dist/ by `just dist` + `just dist-stage`.
docker-build tag=("latest"):
    docker build -t {{ image }}:{{ tag }} .

# Run the image locally via .env (on macOS, DATABASE_URL must use host.docker.internal, not localhost).
docker-run tag=("latest"):
    docker run --rm -p 3000:3000 --env-file .env {{ image }}:{{ tag }}

# --- release ----------------------------------------------------------------

# Bump every workspace crate to VERSION. Needs cargo-edit (`cargo install cargo-edit`).
# Commit the result and merge it before tagging: the release workflow refuses a
# tag whose version doesn't match the manifest.
release-prep VERSION:
    cargo set-version --workspace {{ VERSION }}
    cargo update --workspace
    @echo "Bumped to {{ VERSION }}. Next: git commit --signoff, merge to main, then git tag -s v{{ VERSION }}"

# Cross-compile a static release binary the way CI does. Needs cargo-zigbuild,
# zig, and cargo-auditable; TARGET is e.g. x86_64-unknown-linux-musl or
# aarch64-unknown-linux-musl. `cargo auditable` must precede `zigbuild`.
# The release workflow runs this same command through scripts/cargo-release-build.
dist TARGET:
    cargo auditable zigbuild --release --locked --bin charter --target {{ TARGET }}

# Validate .goreleaser.yaml without building or publishing.
release-check:
    goreleaser check

# CycloneDX SBOM for a single target, matching the release workflow. Needs
# cargo-cyclonedx. Writes charter-TARGET.cdx.json in the workspace root.
sbom TARGET:
    cargo cyclonedx --format json --spec-version 1.5 --target {{ TARGET }} --describe binaries
    mv charter_bin.cdx.json charter-{{ TARGET }}.cdx.json

# ARCH is Docker's name (amd64/arm64), matching the Dockerfile's TARGETARCH.
# Stage a locally-built binary as dist/charter-ARCH for `just docker-build`.
dist-stage TARGET ARCH:
    mkdir -p dist
    cp target/{{ TARGET }}/release/charter dist/charter-{{ ARCH }}

# --- quality ----------------------------------------------------------------

# Format the workspace.
fmt:
    cargo fmt --all

# Formatting check + clippy lints (no tests).
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo clippy -p charter --features pro --all-targets --locked -- -D warnings
    cargo clippy -p cli --features pro --all-targets --locked -- -D warnings
    cargo clippy -p server --features pro --all-targets --locked -- -D warnings

# Fast local gate: formatting, lints, and tests must all pass.
[parallel]
ok: lint test

# Run the test suite (crate unit tests + crates/*/tests). Cap cargo's jobs
# (override with CARGO_BUILD_JOBS or `just test <jobs>`).
test jobs=env_var_or_default("CARGO_BUILD_JOBS", "2"):
    cargo nextest run --workspace --locked --build-jobs {{ jobs }}
    cargo nextest run -p charter --features pro --locked --build-jobs {{ jobs }}
    cargo nextest run -p cli --features pro --locked --build-jobs {{ jobs }}

# Full PR gate (run before opening a PR): fmt check, clippy, then the test suite.
ci: lint test
    @echo "✓ ci passed — fmt, clippy, tests"

# Open an HTML coverage report (uses the cargo-llvm-cov alias).
cov:
    cargo cov

# Print a line-coverage summary table to the terminal (instruments + runs the suite).
cov-summary:
    cargo llvm-cov --workspace --locked --summary-only

# Remove build artifacts.
clean:
    cargo clean

# --- marketing site (sites/charterapp.dev; not a Cargo workspace member) ----

site := "sites/charterapp.dev"
site_cli_md := site / "content/docs/cli.md"

# Regenerate the website CLI reference from the live clap definition.
site-cli-ref:
    cargo run --locked --quiet --bin charter -- dump-cli --format markdown --output {{ site_cli_md }}

# Fail if content/docs/cli.md is out of date with the binary.
site-cli-ref-check:
    #!/usr/bin/env bash
    set -euo pipefail
    tmp="$(mktemp)"
    trap 'rm -f "$tmp"' EXIT
    cargo run --locked --quiet --bin charter -- dump-cli --format markdown --output "$tmp"
    if ! diff -u {{ site_cli_md }} "$tmp"; then
        echo "sites/charterapp.dev/content/docs/cli.md is stale; run: just site-cli-ref" >&2
        exit 1
    fi

# Copy root CHANGELOG.md into the site package (needed before Docker/Wrangler).
site-sync-changelog:
    bash {{ site }}/scripts/sync-changelog.sh

# Local Topcoat dev server for the marketing site.
site-dev: site-sync-changelog
    #!/usr/bin/env bash
    set -euo pipefail
    cd {{ site }}
    command -v topcoat >/dev/null 2>&1 || cargo install topcoat-cli --locked
    topcoat asset bundle
    topcoat dev

# Release binary + asset bundle for the marketing site.
site-build: site-sync-changelog
    #!/usr/bin/env bash
    set -euo pipefail
    cd {{ site }}
    command -v topcoat >/dev/null 2>&1 || cargo install topcoat-cli --locked
    cargo build --release --locked
    topcoat asset bundle --release

# Fast Wrangler dry-run (Worker bundle only; no Cloudflare auth, no Docker image).
site-verify: site-sync-changelog
    #!/usr/bin/env bash
    set -euo pipefail
    cd {{ site }}
    npm install
    npm run cf:verify

# Deploy Worker + Container to Cloudflare (Docker + CLOUDFLARE_API_TOKEN or wrangler login).
site-deploy: site-sync-changelog
    #!/usr/bin/env bash
    set -euo pipefail
    cd {{ site }}
    npm install
    npm run deploy
