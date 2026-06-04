# snaapi task runner — https://github.com/casey/just
# Run `just` (no args) to list recipes. Recipes are the same locally and in CI.

worker_dir := "crates/worker"
image := "snaapi"

# Show available recipes.
default:
    @just --list

# --- binary -----------------------------------------------------------------

# Build the snaapi binary into ~/.cargo/bin (must be on PATH). --locked keeps it reproducible.
install:
    cargo install --path . --locked

# Release build of the binary (target/release/snaapi).
build:
    cargo build --release --locked

# Run the HTTP server locally (loads .env). Pass --start to bring up the compose.yaml db.
serve *args:
    cargo run --locked -- --env-file=.env serve {{args}}

# --- cloudflare worker ------------------------------------------------------

# Compile the worker crate to WASM (release). Use this to check the wasm build without deploying.
worker-build: _ensure-worker-build
    cd {{worker_dir}} && worker-build --release

# Local worker dev server (Cloudflare runtime via wrangler).
worker-dev:
    cd {{worker_dir}} && wrangler dev

# Deploy the worker to Cloudflare. wrangler runs the wasm build itself (see wrangler.toml [build]).
deploy:
    cd {{worker_dir}} && wrangler deploy

# Install worker-build + the wasm32 target if missing (prefers cargo-binstall for speed).
_ensure-worker-build:
    #!/usr/bin/env bash
    set -euo pipefail
    if command -v rustup >/dev/null 2>&1; then
        rustup target add wasm32-unknown-unknown
    fi
    if ! command -v worker-build >/dev/null 2>&1; then
        echo "worker-build not found, installing..."
        if command -v cargo-binstall >/dev/null 2>&1; then
            cargo binstall -y worker-build
        else
            cargo install worker-build
        fi
    fi

# --- container --------------------------------------------------------------

# Build the production image (multi-stage cargo-chef → distroless). tag defaults to latest.
docker-build tag=("latest"):
    docker build -t {{image}}:{{tag}} .

# Run the image locally via .env (on macOS, DATABASE_URL must use host.docker.internal, not localhost).
docker-run tag=("latest"):
    docker run --rm -p 3000:3000 --env-file .env {{image}}:{{tag}}

# --- quality ----------------------------------------------------------------

# Format the workspace.
fmt:
    cargo fmt --all

# CI gate: formatting, lints, and tests must all pass.
ok: && test
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked

# Run the test suite.
test:
    cargo test --workspace --locked

# Full PR gate (run before opening a PR): fmt check + clippy + tests, then the release binary and worker wasm.
ci: ok build worker-build
    @echo "✓ ci passed — fmt, clippy, tests, release binary, and worker wasm"

# Open an HTML coverage report (uses the cargo-llvm-cov alias).
cov:
    cargo cov

# Remove build artifacts.
clean:
    cargo clean
    rm -rf {{worker_dir}}/build {{worker_dir}}/.wrangler
