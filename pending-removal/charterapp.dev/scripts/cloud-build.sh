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

# Laravel Cloud sets CARGO_TARGET_DIR outside this directory, often
# /tmp/cargo-target. The bundle is written there, and that directory is not
# part of the running image.
target_dir="${CARGO_TARGET_DIR:-target}"
target_dir="${target_dir%/}"
asset_src="${target_dir}/release/assets"
if [[ ! -d "$asset_src" ]]; then
  echo "cloud-build: asset bundle missing at ${asset_src}" >&2
  exit 1
fi

rm -rf dist/assets
mkdir -p dist
cp -a "$asset_src" dist/assets
