#!/usr/bin/env bash
# Copy the monorepo-root CHANGELOG.md into this package so Docker/Wrangler
# builds (context = sites/charterapp.dev only) can embed it.
set -euo pipefail

SITE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$SITE/../.." && pwd)"
src="$ROOT/CHANGELOG.md"
dst="$SITE/content/CHANGELOG.md"

if [[ ! -f "$src" ]]; then
  echo "missing repo-root changelog: $src" >&2
  exit 1
fi

mkdir -p "$(dirname "$dst")"
cp "$src" "$dst"
echo "Synced $src → $dst"
