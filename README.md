# OpenBerry

A progressive web app baby tracker, built with **Rust**, **htmx** and **Turso/libSQL**.

It is a responsive, installable baby tracker: log sleep, nursing, bottles, diapers, pumping, solids, growth, medicine, temperature and milestones; get a SweetSpot-style sleep prediction; review a 24-hour timeline and weekly sleep chart; and share tracking with another caregiver.

> Independent open-source project. Not affiliated with Huckleberry Labs. (OpenBerry can *import* a CSV export from the Huckleberry app — see [Features](#features).)

## Stack

- **Server:** Rust with [axum](https://github.com/tokio-rs/axum) 0.8
- **Frontend:** server-rendered HTML with [minijinja](https://github.com/mitsuhiko/minijinja) templates and [htmx](https://htmx.org) 2 for partial updates; component and page styles live in SCSS files under `static/src/styles/`
- **Database:** [Turso/libSQL](https://github.com/tursodatabase/libsql) through the `libsql` crate. Uses an embedded SQLite file by default and the same SQL against a remote Turso database when `TURSO_DATABASE_URL` is set
- **PWA:** web app manifest, service worker, offline fallback page, install prompt, generated PNG icons, optional Web Push notifications
- **Auth:** Argon2id password hashes and opaque session cookies (`HttpOnly`, `SameSite=Lax`, 30 days)

In release builds, templates, CSS, JavaScript, htmx and icons are compiled into the binary with `include_str!` / `include_bytes!`, so the server needs no separate frontend build step. In development (`DEV_RELOAD=1`, or `make dev`), they are read from `templates/` and `static/` on disk for hot reloading.

## Features

- **Family accounts and caregiver sharing:** every signup creates a family with an invite code. A second caregiver can enter the code during signup or from Settings, then sees the same children and logs.
- **Multiple child profiles:** name and birth date, with age shown in days, weeks or months. Edit a child's name or birth date from Settings.
- **One-tap sleep timer:** runs on the device with local storage, then is saved when you tap **Wake up**. A same-second double-tap is discarded; any longer sleep is saved.
- **Nursing timer:** a local left/right timer with switch, pause, save and discard. Saved when you tap **Save nursing** as whole minutes per side (rounded up); any session with at least one second is saved.
- **Quick log dialogs:** bottle (amount and milk type), diaper (wet/dirty/both), pumping (amount and duration), solids, growth (weight/height/head), medicine, temperature, milestones.
- **SweetSpot-style prediction:** blends age-based wake windows with the child's recent logged wake windows. Shows a countdown, sleepy-window time, active-sleep progress ring and expected wake time.
- **Home dashboard:** prediction card, colourful log tiles with the latest value, today's totals, recent logs, delete actions.
- **Reports:** day totals, 24-hour timeline with sleep/feeds/diapers/other lanes, 7-day sleep bars with weekly sleep total and average, and a log list for the selected day with delete and a search box that filters the day's logs by note, foods, medicine or caregiver. The **Export & share** sub-page (`/reports/export`) is the single place for export and share actions: **Share summary** shares a plain-text day summary through the device share sheet when available (and copies it when not; you can also download it as a `.txt` file), **Copy link** copies a direct link to the selected day, **Print day** opens a print-friendly view of the report, **Share insights** shares or copies the last 7 days, the pediatrician visit summary opens from there, and **Download** exports the selected day's logs, a preset window (last 7/14/30/90/365 days), a custom date range, or all of the selected child's logs as CSV or JSON. Today, Reports, Insights and Settings link to this sub-page instead of repeating these buttons.
- **Insights:** weekly averages, 7-day sleep rhythm, age-based sleep/feeding/play guidance, latest growth measurements with the change since the previous record, and milestones list and add form.
- **Notifications hub:** a separate page with recent notifications, this-device controls (enable, send test, clear notifications, turn off), per-device Web Push rules, and the list of your notification devices.
- **Settings:** tabbed sections for Family (family name, invite code with copy button, caregiver list, add and edit children), Tracking (imperial/metric units, what to track, CSV import), Apps (connected AI apps, PWA install instructions), and Account (name, change password, sign out, delete account). Changing your password signs out your other devices. Deleting your account asks for your password; if you are the last caregiver, it also deletes your family, children and logs.
- **Units:** imperial (`oz`, `lb`, `in`, `°F`) or metric (`ml`, `kg`, `cm`, `°C`), stored per family.
- **Local time display:** timestamps are stored in UTC. A `tz_offset` cookie set by the browser renders them in the caregiver's local time.
- **Import logs from CSV:** in Settings, upload a CSV export and pick a format (or Auto-detect). OpenBerry stages a preview (in your browser's time zone) for review before anything is saved, then imports it in the background. Uploading the same file again skips entries that are already logged. Unsupported/unknown rows are reported in the preview (never silently dropped).

  Supported formats:
  - **Huckleberry** — "Export tracking data as CSV" from a child's profile. Expected columns: `Type, Start, End, Duration, Start Condition, Start Location, End Condition, Notes`.
  - **Baby Tracker / Nara (CSV)** — a tolerant parser for common Baby Tracker-style exports. Expected columns (names are flexible): `Type`/`Activity`/`RecordCategory`, a start time (`Start Time`/`Start` or `Date` + `Time`/`StartDate` + `StartTime`), and optionally `End Time`/`EndDate`+`EndTime`, `Duration` (minutes or `HH:MM:SS`), `Amount`/`Quantity`, `Unit`, `Side`/`Subtype`/`RecordSubCategory`, `Notes`. Recognized types include sleep, nursing/breastfeeding, bottle/feed, diaper/potty, pumping, solids/food, growth/weight/height/head, medicine, temperature, milestone, and general activities.
- **MCP for AI assistants:** a remote Model Context Protocol server at `/mcp` lets Claude, ChatGPT and other MCP clients log and query everything above (OAuth 2.1 sign-in, read/write scopes). See [MCP / AI assistants](#mcp--ai-assistants).

## Quick start

### Run it yourself (Rust)

Requirements: a stable Rust toolchain (`rustup default stable`).

```bash
git clone https://github.com/brownac/openberry.git
cd openberry
cp .env.example .env      # optional; defaults work
make run                  # runs cargo run and loads .env if present
```

Or run `cargo run` directly; it reads variables from the process environment. Open <http://localhost:3000>. The local database file `openberry.db` is created, migrated and ready on first boot. (Upgrading from the pre-rename builds? A `huckleberry.db` next to it is adopted automatically on first boot.)

1. Create an account.
2. Add a child (name and birth date).
3. Tap a tile to log something, or tap **Start sleep** for a live timer.
4. Open **Settings** for the invite code, units and the install button.

### Run it with Docker

```bash
docker build -t openberry .
docker run -d --name openberry -p 3000:8080 -v openberry-data:/data openberry
```

Or with the included Compose file (SQLite on a named volume, restarts automatically):

```bash
docker compose up -d --build
docker compose logs -f    # then open http://localhost:3000
```

A prebuilt image from the release workflow is also published to the GitHub container registry (replace the version with a tag from the Releases page; `latest` also works):

```bash
docker pull ghcr.io/brownac/openberry:latest
docker run -d --name openberry -p 3000:8080 -v openberry-data:/data ghcr.io/brownac/openberry:latest
```

The image listens on port 8080 (`PORT=8080`; override with `-e PORT=3000 -p 3000:3000` or `-e BIND_ADDR=0.0.0.0:3000`), runs as a non-root user, and stores its local database at `/data/openberry.db`. The container exposes a health check at `/healthz` that verifies database connectivity (returns `503` when the database is unavailable).

> **Production:** always serve it over HTTPS (the PWA install prompt and service worker require it, `localhost` excepted) — see [Hosting](#hosting). Set `COOKIE_SECURE=1` when you do.

### Hot reload (development)

```bash
make dev
```

This sets `DEV_RELOAD=1` and runs the app:

- Edits to `templates/*.html` are picked up on the next request.
- Edits to `templates/` or `static/` reload open browser tabs.
- Edits to `src/`, `Cargo.toml` or `Cargo.lock` run `cargo build` and restart the server when the build passes. If the build fails, the old server keeps running and the error is printed in the terminal.

No extra tools are needed. To use the env var directly: `DEV_RELOAD=1 cargo run`.

### Commands

```bash
make run       # cargo run (loads .env if present)
make dev       # cargo run with hot reload (DEV_RELOAD=1)
make test      # cargo test
make check     # cargo check
make build     # cargo build --release (templates and static files are embedded)
make test-e2e  # headless browser smoke tests (Playwright)
make clean     # remove target/ and local database files
```

## Configuration

| Variable | Default | Purpose |
| --- | --- | --- |
| `TURSO_DATABASE_URL` | `file:openberry.db` | Embedded SQLite file (`file:...`) or remote Turso URL (`libsql://...`, `https://...`) |
| `TURSO_AUTH_TOKEN` | — | Required for remote Turso databases |
| `BIND_ADDR` | `0.0.0.0:3000` | Listen address. Use `127.0.0.1:3000` to keep it local-only behind a reverse proxy |
| `PORT` | — | Used when `BIND_ADDR` is unset: binds `0.0.0.0:$PORT`. Container platforms such as Vercel set this (the `Dockerfile` sets `PORT=8080`) |
| `COOKIE_SECURE` | off | Set to `1` to add `Secure` to cookies. Also added automatically when `X-Forwarded-Proto: https` is present |
| `MCP_ACCESS_TOKEN_TTL_SECS` | `3600` | MCP OAuth access-token lifetime. Clients silently refresh, so users are not re-prompted |
| `MCP_REFRESH_TOKEN_TTL_SECS` | `31536000` | MCP refresh-token lifetime, sliding on each use (default ~1 year of activity between re-auths) |
| `PUBLIC_BASE_URL` | derived | Optional pin for the public origin used in OAuth discovery. Unset (recommended for self-hosting): derived per request from `X-Forwarded-Proto`/`X-Forwarded-Host`/`Host` |
| `VAPID_PUBLIC_KEY` | — | Web Push: base64url uncompressed P-256 public key. Push stays disabled unless both VAPID keys are set |
| `VAPID_PRIVATE_KEY` | — | Web Push: base64url raw 32-byte VAPID private key. Keep secret and stable; rotating it invalidates existing browser subscriptions |
| `VAPID_SUBJECT` | — | Web Push contact claim: a real `mailto:` email or `https://` URL. Required for push; Apple rejects localhost. |
| `RUST_LOG` | `info` | Tracing filter |
| `DEV_RELOAD` | off | `1` = read templates/static from disk and watch for changes (development only) |
| `OPENBERRY_LOCALE` | `en` | Language tag for this server (for example `fr` or `fr-CA`). Whole UI, push notifications, text summaries and CSV headers use it |
| `OPENBERRY_LOCALES_DIR` | `DATA_DIR/locales` | Directory scanned for external `<tag>.po` files at startup; overrides embedded files with the same locale without a rebuild |

### Translations

OpenBerry uses standard gettext PO files with stable message keys. English (`locales/en.po`) stores the English text in `msgstr` and uses keys such as `reports.count_feed_avg` in `msgid`; those keys are also the default fallback catalogue. One locale is selected per server; there is no per-user language picker.

Every user-visible string must be translatable. Do not hard-code display text in templates, Rust or client TypeScript. Add a stable key to `locales/en.po` with the English text in `msgstr`, and call `t()`/`tn()` in templates and client code or `i18n::tr`/`trf`/`trn`/`trnf` in Rust. This covers labels, buttons, messages, notifications, summaries, CSV headers, manifest text and offline states. Non-UI values stay in English: JSON keys, backup data, import-format headers, route paths, database values, internal logs and MCP/API contracts.

- **Forkers:** copy `locales/en.po` to `locales/<locale>.po`, keep the `msgid` keys unchanged, translate the `msgstr` values (and fill all `msgstr[n]` plural forms), keep the `Plural-Forms` header and the `{placeholders}` unchanged, then rebuild. All `locales/*.po` files are embedded into the binary at build time.
- **Self-hosters:** put `<locale>.po` in `OPENBERRY_LOCALES_DIR` (default `DATA_DIR/locales`, where `DATA_DIR` defaults to `./data`) and set `OPENBERRY_LOCALE=<locale>`; restart the server, no rebuild needed. With Docker/Compose, place the file in the mounted `/data/locales` directory and set `OPENBERRY_LOCALE` and `OPENBERRY_LOCALES_DIR=/data/locales`.
- Resolution tries the exact tag (`fr-CA`), then the base language (`fr`), then English. Missing entries fall back to English. A malformed PO file for the selected locale, or an unknown selected locale, stops startup. Entries marked `fuzzy` are ignored.
- PO messages must be UTF-8 and contain plain text; use sentence strings with named placeholders such as `{name}` and `{count}`, not HTML. JSON keys, backup data, import-format headers, route paths, database values, internal logs and MCP/API contracts stay in English.

## MCP / AI assistants

OpenBerry exposes a remote [Model Context Protocol](https://modelcontextprotocol.io) server at **`/mcp`** on the same origin as the app, e.g. `https://baby.example.com/mcp`. In Claude (Settings → Connectors → Add custom connector) or ChatGPT (developer mode → custom connector), paste that URL; the app drives an OAuth 2.1 flow (Authorization Code + PKCE, dynamic client registration) and you approve access on a consent page here.

- **Scopes:** `read` (children, logs, reports, insights, timers) and `write` (log/edit/delete, timers, settings). You choose at consent time; write implies read.
- **Tokens:** access tokens live 1 hour and are silently refreshed; refresh tokens rotate and last ~1 year of activity (`MCP_*_TTL_SECS` above), so re-authentication is rare. Revoke any app instantly in **Settings → Connected AI apps**.
- **Tools (36):** family profile and children (`create_child`, `update_child`), dashboard / SweetSpot prediction / day report / insights, event search and CRUD (`log_sleep`, `log_nursing`, `log_bottle`, `log_diaper`, `log_pumping`, `log_solids`, `log_growth`, `log_medicine`, `log_temperature`, `log_milestone`, `update_event`, `delete_event`), the live sleep/nursing timers, and settings (name, family name, units, tracked kinds). **New:** `list_family_caregivers` lists all family caregivers with their names, roles and emails. Times are RFC 3339 with a UTC offset; amounts are canonical metric (ml, g, mm, °C).
- The public origin for discovery is derived from each request (`X-Forwarded-Proto`/`Host`), so no MCP configuration is needed behind a reverse proxy. Hosted Claude/ChatGPT connectors still need the app to be reachable at a stable public HTTPS URL.
- CSV import stays web-only (Settings), and joining a family by invite code is not exposed over MCP.

## Using Turso

Local mode is a SQLite file opened through libSQL. The same code runs against Turso Cloud when you change the URL:

```bash
turso db create openberry
turso db show openberry --url          # libsql://openberry-<org>.turso.io
turso db tokens create openberry       # auth token
```

Export them in your shell, or put them in `.env` and start with `make run`:

```dotenv
TURSO_DATABASE_URL=libsql://openberry-<org>.turso.io
TURSO_AUTH_TOKEN=<token>
```

To load `.env` with plain `cargo run`: `set -a; source .env; set +a`.

The schema is created with `CREATE TABLE IF NOT EXISTS` on boot. Queries use parameter binding.

## Hosting

Pick whichever fits you — all options run the same single container/binary; only the database location and TLS differ.

### Option A: a small VPS with Docker + an HTTPS reverse proxy

The simplest self-hosted setup: run the Compose file on a $5 VPS, in front of [Caddy](https://caddyserver.com) (automatic HTTPS). Bind the app to localhost only:

```yaml
# docker-compose.override.yml (or edit docker-compose.yml)
services:
  openberry:
    ports: !override
      - "127.0.0.1:3000:8080"
    environment:
      COOKIE_SECURE: "1"
```

```caddyfile
# /etc/caddy/Caddyfile — DNS for your hostname must point at the VPS
baby.example.com {
	reverse_proxy 127.0.0.1:3000
}
```

Then `docker compose up -d --build` and `systemctl reload caddy`. Caddy provisions a Let's Encrypt certificate and sets `X-Forwarded-Proto: https`, which OpenBerry honours.

### Option B: any container host + Turso (Fly.io, Railway, Render, …)

If your host's filesystem is ephemeral, point OpenBerry at a remote Turso database and persistence is handled for you:

1. Create the database and token (see [Using Turso](#using-turso)).
2. Deploy the `Dockerfile` and set these environment variables on the host:
   - `TURSO_DATABASE_URL=libsql://openberry-<org>.turso.io`
   - `TURSO_AUTH_TOKEN=<token>`
   - `COOKIE_SECURE=1`
3. Make sure the host routes traffic to the port the app binds — the image defaults to `PORT=8080` (`EXPOSE 8080`), or set your platform's `PORT`.

### Option C: Vercel with Turso

Vercel builds the root `Dockerfile` as a container Function (Container Runtime, Beta) and routes all traffic to `$PORT` (8080 in the image; an unprivileged port so the non-root user can bind it). The container filesystem is ephemeral, so the database **must** be remote Turso — the server refuses to start on Vercel with a local `file:` database. The schema is created automatically on first boot, so a fresh Turso database needs no migration step.

```bash
# 1. Log in to both services (browser flows, once)
turso auth login
vercel login          # or: npm i -g vercel

# 2. Create a fresh remote database and get its URL + token
turso db create openberry --location <nearest-id>   # optional; `turso db locations` lists IDs
turso db show openberry --url                                # libsql://openberry-<org>.turso.io
TURSO_URL=$(turso db show openberry --url)
TURSO_TOKEN=$(turso db tokens create openberry)

# 3. Create/link the Vercel project and set production env vars
vercel link           # creates a project for this directory
vercel env add TURSO_DATABASE_URL production --value "$TURSO_URL"
vercel env add TURSO_AUTH_TOKEN production --value "$TURSO_TOKEN"
vercel env add COOKIE_SECURE production --value 1
vercel env add PORT production --value 8080   # must match the port the server binds

# 4. Deploy
vercel deploy --prod
curl https://<your-deployment-url>/healthz   # expect: {"status":"ok","db":"ok","version":"..."}
```

Notes:

- On a new project Vercel detects the `Dockerfile` and selects the Container preset; if the project already exists with another framework, run `vercel project update --framework container --yes` first, then redeploy.
- Add the same variables to `preview` (with a separate Turso database/token) if you want preview deployments to work, or leave them unset so previews fail loudly instead of touching production data.
- Never commit the token: it lives only in `.env` locally and in your host's env vars remotely. Rotate it with `turso db tokens create openberry` if it leaks.
- Instances scale to zero when idle and get `SIGTERM` on scale-in (30s grace); the server shuts down gracefully on that signal. Sleeping/waking icons and timers are client-side, so serverless scale-in does not lose logged events — everything goes through Turso.

### Backups

- **Local SQLite:** stop the app (or use `docker compose down`), then copy `/data/openberry.db` (Docker volume `openberry-data`) or `./openberry.db` (cargo runs). One-liner for the Compose volume:

  ```bash
  docker run --rm -v openberry-data:/data -v "$PWD":/backup alpine cp /data/openberry.db /backup/openberry-backup.db
  ```

- **Scheduled local JSON backups (optional):** for self-hosted deployments, set `OPENBERRY_BACKUP_DIR` to a writable directory (ideally a mounted volume). OpenBerry will periodically write a timestamped full-family backup JSON file per family (`openberry-backup-family-<id>-<timestamp>.json`). Configure with:
  - `OPENBERRY_BACKUP_DIR` — enables scheduled backups
  - `OPENBERRY_BACKUP_INTERVAL_HOURS` — run interval in hours (default: `24`); `OPENBERRY_BACKUP_INTERVAL_MINUTES` overrides this when set
  - `OPENBERRY_BACKUP_RETENTION` — number of backup files to keep per family (default: `7`)

  These files contain family data (names, logs, photos) — treat them like the database. This is a local-only first slice (no external upload/encryption); for off-machine copies, sync the backup directory with your own tooling.

- **Turso:** use Turso's backup/export tooling (`turso db export --help`), or rely on Turso point-in-time recovery for your plan.

### Updating

```bash
git pull
docker compose up -d --build      # Docker/Compose installs built from source
# or: docker pull ghcr.io/brownac/openberry:latest   # prebuilt image (then restart)
# or: make build && systemctl restart openberry   # cargo/binary installs
```

The schema migrates in place on boot (`CREATE TABLE IF NOT EXISTS` plus additive changes), and a pre-rename `huckleberry.db` is adopted automatically — but back up before major upgrades anyway.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md). In short: `make dev` for hot reload, `make test` / `make check` before submitting, and verify `static/app.js`, `static/style.css`, `static/sw.js` and the manifest parse cleanly (commands in CONTRIBUTING.md). The browser script lives in `static/src/*.ts` and is bundled into `static/app.js` with `npm run build:js`. Styles live in `static/src/styles/**/*.scss` and compile into `static/style.css` with `npm run build:css`. Both bundles are committed, so the server build needs no Node.js.

### Headless browser tests

Playwright drives headless Chromium against a temporary app instance on
`http://127.0.0.1:3100`, with its own SQLite database under `target/e2e/`
(your local `openberry.db` is not touched).

```bash
npm ci
npx playwright install chromium   # once, downloads the browser
npm run test:e2e                  # or: make test-e2e
```

Tests live in `e2e/` and run headless by default. To watch a run, use
`npx playwright test --headed`; for the interactive runner, use
`npx playwright test --ui`.

### CI and releases

Two GitHub Actions workflows are included:

- **CI** (`.github/workflows/ci.yml`) runs on every push and pull request: `cargo test`, `cargo check`, the frontend checks from [CONTRIBUTING.md](CONTRIBUTING.md), and `docker build`. It uses no secrets, so it works unchanged on forks.
- **Release** (`.github/workflows/release.yml`) runs when you push a tag that starts with `v` (for example `v2026.12.30-1605Z`). It checks that the tag matches the version in `Cargo.toml`, builds the Docker image and pushes it to `ghcr.io/<owner>/<repo>` (the GitHub container registry) with two tags: the version and `latest`. It then creates a GitHub release with auto-generated notes. It uses only the built-in `GITHUB_TOKEN`, so a fork that pushes its own tag publishes to its own registry name with no setup and no secrets.

#### Versioning

Versions are UTC timestamps without leading zeros: `YYYY.M.D-HHMMZ`, for example `2026.12.30-1605Z`. The `Z` marks UTC; it also keeps the time part valid for Cargo when it has a leading zero. The version lives in `Cargo.toml` and is a normal commit, not an automatic bump. To make a release:

```bash
make version                  # prints the timestamp to put in Cargo.toml
git commit -am "Release <version>"
git tag "v<version>"
git push --follow-tags
```

The binary appends the short commit as build metadata when it is known: `2026.12.30-1605Z+gf409c04`. That is what **Settings → Version**, `/healthz` and MCP show. Local builds get the commit from `git`; Docker builds get it from the `GIT_SHA` build argument in the release workflow. Without git or that argument (a source tarball), only the Cargo.toml version is shown.

Forks do not need to change any of this. They can keep the upstream version, or bump and tag releases under their own registry name. The old CircleCI config (`.circleci/config.yml`) still deploys `main` to Vercel and is independent of these workflows.

## PWA behavior

- `/manifest.webmanifest` defines `OpenBerry - Baby Tracker`, standalone display, theme colours and simple SVG/PNG icons.
- `/sw.js` pre-caches the CSS, JavaScript, htmx, icon sprite, icons and the `/offline` page.
- Static assets are network-first with a cache fallback for offline. Navigations are network-first and **not cached**, because pages contain private logs. When offline, navigation shows the cached offline page.
- Starting timers works offline because timers run on the device. Finishing a timer saves it to the server; if the save fails, it is retried when the device is back online. Other logs need a connection and offline writes are not queued.

The service worker requires HTTPS (or `localhost`) to register.

### Web Push notifications

If `VAPID_PUBLIC_KEY` and `VAPID_PRIVATE_KEY` are set, caregivers can manage notifications in the **Notifications** page in the main navigation. It shows recent notifications sent to your devices, controls for this device (enable notifications, send test, clear notifications, turn off this device), the list of your notification devices, and per-device Web Push rules. Each device has its own rules: who to notify (other caregivers, yourself on other devices, yourself on the originating device, MCP/API actions, import summaries), which children, which activities/actions, a per-activity delay in minutes, quiet hours, message detail, badge behaviour, and timezone. Delayed notifications are stored in a durable outbox (`push_deliveries`) and sent by a background worker; on serverless hosts a delayed push may not be sent until the app next wakes, so a long-running Docker/VPS deployment gives exact timing. Notes are never included in push payloads. Use **Clear notifications** in the **Notifications** page to close shown notifications on that device, clear the recent list, and reset the app icon badge. On iOS, the PWA must be added to the Home Screen and notifications enabled from that installed app (iOS 16.4+).

Feeding and sleep reminders live on the same page. They are family-wide: enable a feeding reminder and pick an interval from 1 to 12 hours (it fires once per missed bottle/nursing gap and pauses during a nursing timer), and/or enable a sleep reminder (it fires once when SweetSpot says the wake window is open). Reminders use the existing push outbox, so device quiet hours and child filters still apply, and each reminder has a fixed message (no notes). Owners and editors can change reminders; viewers see read-only values. The reminder worker runs inside the server alongside the push worker, so it needs a long-running deployment. Generate keys once, for example with `npx web-push generate-vapid-keys --json`, then set the public/private values and `VAPID_SUBJECT` (a real `mailto:` email or `https://` URL; Apple rejects `localhost` with `403 BadJwtToken`) in the server environment. Rotating the key pair invalidates existing browser subscriptions; users then need to turn notifications off/on again on the Notifications page.

## Project layout

```
Cargo.toml
src/
  main.rs       startup, bind address, graceful shutdown
  db.rs         libSQL connection, schema and queries
  auth.rs       password hashing, sessions, families, invite codes
  domain.rs     time/unit formatting, SweetSpot logic, reports, timelines, insights
  web.rs        axum routes, handlers, validation, view models
  importer.rs   CSV import parsing (Huckleberry, Baby Tracker/Nara)
  jobs.rs       background import job worker
  oauth.rs      OAuth 2.1 authorization server for MCP (discovery, DCR, PKCE, tokens)
  mcp.rs        MCP Streamable HTTP endpoint (auth, JSON-RPC dispatch)
  mcp/tools.rs  MCP tool definitions and implementations
  dev.rs        DEV_RELOAD file watcher
templates/      minijinja HTML templates (compiled into the binary)
static/src/     TypeScript sources and SCSS styles
static/         Compiled CSS, bundled app.js, htmx, SVG sprite, manifest, service worker, icons
package.json    frontend dev tools (esbuild, Sass, TypeScript) and scripts
tsconfig.json   TypeScript configuration
docker-compose.yml  local Docker hosting (SQLite volume)
```

## Notes and limits

This is a bootstrap clone focused on the core tracking loop. It does not include:

- Berry / AI coach, paid professional sleep plans, or subscription billing
- predictive reminders (for example SweetSpot-due nudges independent of a logged event)
- photo attachments for milestones
- native widgets or app-store packages
- password reset or email verification
- offline log writes and conflict sync
- multi-server real-time updates (caregivers see changes on their next page load or htmx refresh)

Time zones use the browser's current UTC offset, not a named IANA zone, so historical logs can shift by an hour across daylight-saving changes. The content in **Insights** is general guidance, not medical advice.

## License

MIT — see [LICENSE](LICENSE). The bundled `static/htmx.min.js` is htmx (BSD 2-Clause); Rust dependencies carry their own licenses (see `Cargo.lock`). Security reports: see [SECURITY.md](SECURITY.md).

OpenBerry stores your family's tracking data in the database *you* configure — self-hosting means you're responsible for its security and backups.
