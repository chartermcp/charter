FROM mcr.microsoft.com/devcontainers/rust:1-1-bookworm

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        postgresql-client \
        pkg-config \
        libssl-dev \
        clang \
    && rm -rf /var/lib/apt/lists/*

USER vscode

RUN rustup target add wasm32-unknown-unknown \
    && rustup component add clippy rustfmt
