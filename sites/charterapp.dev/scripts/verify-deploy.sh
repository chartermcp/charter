#!/usr/bin/env bash
# Verify Cloudflare Worker + Containers config locally (no deploy, no secrets).
#
# Fast path: bundles the Worker and validates wrangler.jsonc bindings.
# Does NOT build the container image (use verify-container-image.sh for that).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if ! command -v npx >/dev/null 2>&1; then
  echo "npx is required (Node.js 20+)." >&2
  exit 1
fi

if [[ ! -d node_modules/wrangler ]]; then
  echo "Installing npm deps (wrangler)..."
  npm install
fi

required=(
  Dockerfile
  wrangler.jsonc
  worker/src/index.ts
  worker/src/install-sh.ts
  package.json
)
for f in "${required[@]}"; do
  if [[ ! -e "$f" ]]; then
    echo "Missing required deploy file: $f" >&2
    exit 1
  fi
done

OUTDIR="${WRANGLER_VERIFY_OUTDIR:-/tmp/charter-wrangler-verify}"
rm -rf "$OUTDIR"

echo "Wrangler dry-run (Worker bundle only; containers-rollout=none)..."
# Prefer the local binary so a broken system `npx` cannot mask project Wrangler.
# --config pins wrangler.jsonc when invoked from the monorepo via just site-verify.
WRANGLER="${ROOT}/node_modules/.bin/wrangler"
if [[ ! -x "$WRANGLER" ]]; then
  echo "Missing $WRANGLER after npm install." >&2
  exit 1
fi
"$WRANGLER" deploy --config wrangler.jsonc --dry-run --containers-rollout none --outdir "$OUTDIR"

if [[ ! -f "$OUTDIR/index.js" ]]; then
  echo "Expected bundled Worker at $OUTDIR/index.js" >&2
  exit 1
fi

if ! grep -q 'charter-install' "$OUTDIR/index.js"; then
  echo "Worker bundle missing install.sh script text (charter-install)" >&2
  exit 1
fi

echo "OK: Worker bundle written to $OUTDIR"
echo "Bindings: CHARTER_APP (CharterApp DO), SITE_ORIGIN, DOWNLOADS_BASE_URL, container image ./Dockerfile (not built in this check)."
