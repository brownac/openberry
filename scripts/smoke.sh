#!/usr/bin/env bash
set -euo pipefail

# Smoke checks for OpenBerry.
# Run from the repository root.

echo "==> cargo check"
cargo check

echo "==> cargo test"
cargo test

echo "==> frontend checks (if node_modules present)"
if [ -d node_modules ]; then
  npm run check:js
  node --check static/app.js
  node --check static/sw.js
else
  echo "node_modules missing; skipped JS checks"
fi

echo "==> OK"
