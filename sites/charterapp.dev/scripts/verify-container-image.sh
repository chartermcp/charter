#!/usr/bin/env bash
# Optional: build the production container image locally (slow; no Cloudflare auth).
# Use before first deploy or when changing Dockerfile / Rust deps.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if ! docker info >/dev/null 2>&1; then
  echo "Docker is not running. Start Docker Desktop (or a compatible engine)." >&2
  exit 1
fi

bash "$ROOT/scripts/sync-changelog.sh"

TAG="${CHARTER_IMAGE_TAG:-charter-site:verify}"
echo "Building $TAG from Dockerfile (this can take several minutes)..."
docker build --platform linux/amd64 -t "$TAG" -f Dockerfile .

echo "OK: image $TAG"
echo "Smoke (optional): docker run --rm -e PORT=8080 -p 8080:8080 $TAG & curl -sf http://127.0.0.1:8080/health"
