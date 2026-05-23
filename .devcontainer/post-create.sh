#!/usr/bin/env bash
set -euo pipefail

# sqlx-cli for managing the postgres schema
if ! command -v sqlx >/dev/null 2>&1; then
  cargo install sqlx-cli --no-default-features --features postgres,rustls --locked
fi

# worker-build + wrangler for the Cloudflare Worker crate
if ! command -v worker-build >/dev/null 2>&1; then
  cargo install worker-build --locked
fi
npm install -g wrangler

# Seed .env from the example so DATABASE_URL is populated for local tooling
if [ ! -f .env ]; then
  cat > .env <<'EOF'
DATABASE_URL=postgres://pguser:pgpassword@postgres:5432/pgdb
EOF
fi

cargo fetch
