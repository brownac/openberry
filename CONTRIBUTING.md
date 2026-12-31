# Contributing to OpenBerry

Thanks for your interest! OpenBerry is a single-binary Rust web app
(axum + minijinja + htmx + libSQL). The frontend script is written in
TypeScript under `static/src/` and bundled into `static/app.js` with
esbuild. Styles are written in SCSS under `static/src/styles/` and
compiled into `static/style.css` with Sass. Both bundles are committed,
so running or building the server needs no Node.js.

## Getting started

You need a stable Rust toolchain (`rustup default stable`). To edit the
frontend script, you also need Node.js and npm. Then:

```bash
git clone https://github.com/brownac/openberry.git
cd openberry
cp .env.example .env   # optional; the defaults work for local runs
make dev               # hot-reload dev server on http://localhost:3000
```

`make dev` runs with `DEV_RELOAD=1`: template/static edits are picked up
live, and Rust edits rebuild and restart the server. For frontend work,
run `npm install` once, then `npm run watch:js` and `npm run watch:css`
in other terminals (or `npm run build:js` / `npm run build:css` after
each edit) to rebuild `static/app.js` and `static/style.css`. `make dev`
starts both watchers automatically when the dependencies are installed.

For browser tests, install Chromium once with `npx playwright install chromium`,
then run `npm run test:e2e` (or `make test-e2e`).

## Before opening a pull request

```bash
make test                                   # cargo test
make check                                  # cargo check
npm ci
npm run check:js                            # TypeScript type check
npm run build:js                            # rebuild static/app.js
git diff --exit-code static/app.js          # committed bundle must be current
npm run build:css                           # rebuild static/style.css
git diff --exit-code static/style.css      # committed stylesheet must be current
node --check static/app.js
node --check static/sw.js
node -e "JSON.parse(require('fs').readFileSync('static/manifest.webmanifest','utf8')); console.log('manifest ok')"
npm run test:e2e                            # headless browser smoke test
```

Edit `static/src/*.ts` rather than `static/app.js` (the bundle is
overwritten by `npm run build:js`). Edit files under `static/src/styles/`
rather than `static/style.css` (overwritten by `npm run build:css`).
User-visible strings use `i18n::tr`/`trf`/`trn` in Rust, `t()`/`tn()` in
templates, and `t()`/`tn()` from `static/src/i18n.ts` in client code. Calls
use stable message keys from `locales/en.po`; keep English text in `msgstr`.
Add new keys and their English text to `locales/en.po`; `locales/*.po` files
are embedded by `build.rs`. Translation instructions are in the README
(Translations).
Please keep changes focused, don't
commit `.env`, database files, or build output (`target/`, `node_modules/`),
and make sure release builds still work (`make build`) — release mode embeds
`templates/` and `static/` into the binary, so a broken template path can
pass in dev and fail in release.

## Reporting bugs

Open a GitHub issue with what you did, what you expected, and what happened
(including browser/device, and whether you run local SQLite or remote
Turso). For anything security-sensitive, see [SECURITY.md](SECURITY.md)
instead of opening a public issue.
