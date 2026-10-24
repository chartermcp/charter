# Cloudflare Containers image for the Charter marketing site (Topcoat / Rust).
# Build context: sites/charterapp.dev/ (this directory). Target: linux/amd64.
# Listens on 8080.

FROM rust:1.99-bookworm AS builder
WORKDIR /app
RUN cargo install topcoat-cli --locked
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY assets ./assets
# content/CHANGELOG.md is synced from the monorepo root before this build
# (scripts/sync-changelog.sh); the Docker context is this directory only.
COPY content ./content
RUN cargo build --release \
  && topcoat asset bundle --release \
  && mkdir -p /out \
  && cp target/release/charter-site /out/charter-site \
  && cp -R target/release/assets /out/assets

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates \
  && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /out/charter-site /app/charter-site
COPY --from=builder /out/assets /app/assets
ENV HOST=0.0.0.0
ENV PORT=8080
ENV SITE_ORIGIN=https://charterapp.dev
EXPOSE 8080
CMD ["/app/charter-site"]
