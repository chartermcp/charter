#!/usr/bin/env bash
set -euo pipefail

if [ ! -f .env ]; then
    cp .env.example .env
fi

sudo chown -R vscode:vscode /usr/local/cargo /usr/local/rustup

rustup toolchain install
node --version
npm --version

npm ci
cargo fetch
