# Contributing to OpenBerry

Thanks for your interest! OpenBerry is a single-binary Rust web app
(axum + minijinja + htmx + libSQL) with no separate frontend build step.

## Getting started

You need a stable Rust toolchain (`rustup default stable`) and, for the
frontend checks below, Node.js. Then:

```bash
git clone https://github.com/brownac/openberry.git
cd openberry
cp .env.example .env   # optional; the defaults work for local runs
make dev               # hot-reload dev server on http://localhost:3000
```

`make dev` runs with `DEV_RELOAD=1`: template/static edits are picked up
live, and Rust edits rebuild and restart the server.

## Before opening a pull request

```bash
make test                                   # cargo test
make check                                  # cargo check
node --check static/app.js
node --check static/sw.js
node -e "JSON.parse(require('fs').readFileSync('static/manifest.webmanifest','utf8')); console.log('manifest ok')"
```

Please keep changes focused, don't commit `.env`, database files, or build
output (`target/`), and make sure release builds still work
(`make build`) — release mode embeds `templates/` and `static/` into the
binary, so a broken template path can pass in dev and fail in release.

## Reporting bugs

Open a GitHub issue with what you did, what you expected, and what happened
(including browser/device, and whether you run local SQLite or remote
Turso). For anything security-sensitive, see [SECURITY.md](SECURITY.md)
instead of opening a public issue.
