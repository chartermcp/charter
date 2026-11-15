#!/usr/bin/env bash
# Laravel Cloud build command for this package. Run from anywhere; the script
# cds to the package root. See DEPLOY.md for the dashboard settings.
set -euo pipefail

cd "$(dirname "$0")/.."

export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:${PATH}"

# The CLI must match the topcoat crate. A different CLI writes a bundle this
# binary cannot serve.
cargo install topcoat-cli --version 0.12.0 --locked
cargo build --release --locked
topcoat asset bundle --release

rm -rf dist/assets
mkdir -p dist
cp -a target/release/assets dist/assets
