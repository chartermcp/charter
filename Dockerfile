# syntax=docker/dockerfile:1

# Multi-stage build for the `snaapi` binary using cargo-chef for dependency-layer
# caching: dependencies are compiled once and only rebuilt when Cargo.toml /
# Cargo.lock change, so source-only edits get a fast incremental build.

# ---- chef: shared base, pins the toolchain to match the dev environment ----
FROM rust:1.96-bookworm AS chef
RUN cargo install cargo-chef --locked
WORKDIR /app

# ---- planner: distill the workspace into a dependency recipe ----
FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

# ---- builder: cook deps (cached), then build the binary ----
FROM chef AS builder
# Build deps for common *-sys crates (aws-lc-rs/ring for rustls, etc.).
# This layer lives only in the builder and never reaches the final image.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        pkg-config \
        cmake \
        clang \
    && rm -rf /var/lib/apt/lists/*
COPY --from=planner /app/recipe.json recipe.json
# Cache the dependency build. Scoped to `--bin snaapi` so the wasm-only worker
# crate (crates/worker) is never pulled into a host-target build.
RUN cargo chef cook --release --recipe-path recipe.json --bin snaapi
COPY . .
RUN cargo build --release --locked --bin snaapi \
    && strip target/release/snaapi

# Final image: distroless (no shell, runs as non-root) for minimal attack surface.
FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=builder /app/target/release/snaapi /usr/local/bin/snaapi
# `serve` binds 0.0.0.0:3000 by default.
EXPOSE 3000

# Liveness probe via the binary itself — distroless has no shell or curl, so
# `snaapi health` GETs /healthz on the default endpoint (http://localhost:3000)
# and exits non-zero on failure. start-period covers migrations on first start;
# use `snaapi health --ready` (/readyz) if you'd rather gate on the database.
HEALTHCHECK --interval=30s --timeout=3s --start-period=15s --retries=3 \
    CMD ["/usr/local/bin/snaapi", "health"]

# `serve` requires DATABASE_URL in the environment (inject at `docker run` time);
# it applies migrations on start. Override CMD for other roles, e.g. ["work"].
ENTRYPOINT ["/usr/local/bin/snaapi"]
CMD ["serve"]
