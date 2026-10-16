#!/usr/bin/env bash
# Deploy Charter to Cloudflare Containers via Wrangler.
# Requires: Docker running, wrangler auth (login or CLOUDFLARE_API_TOKEN).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if ! command -v npx >/dev/null 2>&1; then
  echo "npx is required (Node.js). Install Node 20+ and retry." >&2
  exit 1
fi

if ! docker info >/dev/null 2>&1; then
  echo "Docker is not running. Start Docker Desktop (or a compatible engine) for image builds." >&2
  exit 1
fi

if [[ ! -d node_modules/wrangler ]]; then
  echo "Installing npm deps (wrangler)..."
  npm install
fi

echo "Building Topcoat release binary + asset bundle (optional local check)..."
cargo build --release
topcoat asset bundle --release

echo "Deploying Worker + Container image with Wrangler..."
echo "(Run npm run cf:verify first for a fast local check without building the image.)"
# --config pins wrangler.jsonc when invoked from the monorepo via just site-deploy.
npx wrangler deploy --config wrangler.jsonc "$@"

echo "Done. Confirm: curl -i https://charterapp.dev/health"
