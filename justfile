# charter task runner — https://github.com/casey/just
# Run `just` (no args) to list recipes. Recipes are the same locally and in CI.

image := env("CHARTER_IMAGE", "charter")

# Show available recipes.
default:
    @just --list

# --- binary -----------------------------------------------------------------

# Build the charter binary into ~/.cargo/bin (must be on PATH). --locked keeps it reproducible.
install:
    cargo install --path . --locked

# Release build of the binary (target/release/charter).
build:
    cargo build --release --locked

# Run the HTTP server locally (loads .env). Bring the db up first with `docker compose up -d`.
serve *args:
    cargo run --locked -- serve {{ args }}

# --- container --------------------------------------------------------------

# Build the production image (multi-stage cargo-chef → distroless). tag defaults to latest.
docker-build tag=("latest"):
    docker build --platform=linux/amd64 -t {{ image }}:{{ tag }} .

# Run the image locally via .env (on macOS, DATABASE_URL must use host.docker.internal, not localhost).
docker-run tag=("latest"):
    docker run --platform=linux/amd64 --rm -p 3000:3000 --env-file .env {{ image }}:{{ tag }}

# --- quality ----------------------------------------------------------------

# Format the workspace.
fmt:
    cargo fmt --all

# Formatting check + clippy lints (no tests).
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked

# Fast local gate: formatting, lints, and tests must all pass.
[parallel]
ok: lint test

# Run the test suite.
test:
    cargo nextest run --workspace --locked

# Full PR gate (run before opening a PR): fmt check + clippy + coverage (runs tests), then the release binary.
[parallel]
ci: lint cov-summary build
    @echo "✓ ci passed — fmt, clippy, coverage, and release binary"

# Open an HTML coverage report (uses the cargo-llvm-cov alias).
cov:
    cargo cov

# Print a line-coverage summary table to the terminal (instruments + runs the suite).
cov-summary:
    cargo llvm-cov --workspace --locked --summary-only

# Remove build artifacts.
clean:
    cargo clean
