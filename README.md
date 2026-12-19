# AugustBerry

A progressive web app baby tracker, built with **Rust**, **htmx** and **Turso/libSQL**.

It is a responsive, installable baby tracker: log sleep, nursing, bottles, diapers, pumping, solids, growth, medicine, temperature and milestones; get a SweetSpot-style sleep prediction; review a 24-hour timeline and weekly sleep chart; and share tracking with another caregiver.

> Independent project for learning. Not affiliated with Huckleberry Labs.

## Stack

- **Server:** Rust with [axum](https://github.com/tokio-rs/axum) 0.8
- **Frontend:** server-rendered HTML with [minijinja](https://github.com/mitsuhiko/minijinja) templates and [htmx](https://htmx.org) 2 for partial updates
- **Database:** [Turso/libSQL](https://github.com/tursodatabase/libsql) through the `libsql` crate. Uses an embedded SQLite file by default and the same SQL against a remote Turso database when `TURSO_DATABASE_URL` is set
- **PWA:** web app manifest, service worker, offline fallback page, install prompt, generated PNG icons
- **Auth:** Argon2id password hashes and opaque session cookies (`HttpOnly`, `SameSite=Lax`, 30 days)

In release builds, templates, CSS, JavaScript, htmx and icons are compiled into the binary with `include_str!` / `include_bytes!`, so the server needs no separate frontend build step. In development (`DEV_RELOAD=1`, or `make dev`), they are read from `templates/` and `static/` on disk for hot reloading.

## Features

- **Family accounts and caregiver sharing:** every signup creates a family with an invite code. A second caregiver can enter the code during signup or from Settings, then sees the same children and logs.
- **Multiple child profiles:** name and birth date, with age shown in days, weeks or months.
- **One-tap sleep timer:** runs on the device with local storage, then is saved when you tap **Wake up**. A same-second double-tap is discarded; any longer sleep is saved.
- **Nursing timer:** a local left/right timer with switch, pause, save and discard. Saved when you tap **Save nursing** as whole minutes per side (rounded up); any session with at least one second is saved.
- **Quick log dialogs:** bottle (amount and milk type), diaper (wet/dirty/both), pumping (amount and duration), solids, growth (weight/height/head), medicine, temperature, milestones.
- **SweetSpot-style prediction:** blends age-based wake windows with the child's recent logged wake windows. Shows a countdown, sleepy-window time, active-sleep progress ring and expected wake time.
- **Home dashboard:** prediction card, colourful log tiles with the latest value, today's totals, recent logs, delete actions.
- **Reports:** day totals, 24-hour timeline with sleep/feeds/diapers/other lanes, 7-day sleep bars, and a log list for the selected day with delete.
- **Insights:** weekly averages, 7-day sleep rhythm, age-based sleep/feeding/play guidance, milestones list and add form.
- **Settings:** family name, invite code with copy button, caregiver list, add child, imperial/metric units, PWA install instructions, sign out.
- **Units:** imperial (`oz`, `lb`, `in`, `°F`) or metric (`ml`, `kg`, `cm`, `°C`), stored per family.
- **Local time display:** timestamps are stored in UTC. A `tz_offset` cookie set by the browser renders them in the caregiver's local time.

## Quick start

```bash
cp .env.example .env      # optional; defaults work
make run                  # runs cargo run and loads .env if present
```

Or run `cargo run` directly; it reads variables from the process environment. Open <http://localhost:3000>. The local database file `huckleberry.db` is created, migrated and ready on first boot.

1. Create an account.
2. Add a child (name and birth date).
3. Tap a tile to log something, or tap **Start sleep** for a live timer.
4. Open **Settings** for the invite code, units and the install button.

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
make clean     # remove target/ and local database files
```

## Using Turso

Local mode is a SQLite file opened through libSQL. The same code runs against Turso Cloud when you change the URL:

```bash
turso db create huckleberry
turso db show huckleberry --url          # libsql://huckleberry-<org>.turso.io
turso db tokens create huckleberry       # auth token
```

Export them in your shell, or put them in `.env` and start with `make run`:

```dotenv
TURSO_DATABASE_URL=libsql://huckleberry-<org>.turso.io
TURSO_AUTH_TOKEN=<token>
```

To load `.env` with plain `cargo run`: `set -a; source .env; set +a`.

The schema is created with `CREATE TABLE IF NOT EXISTS` on boot. Queries use parameter binding.

## Configuration

| Variable | Default | Purpose |
| --- | --- | --- |
| `TURSO_DATABASE_URL` | `file:huckleberry.db` | Embedded SQLite file (`file:...`) or remote Turso URL (`libsql://...`, `https://...`) |
| `TURSO_AUTH_TOKEN` | — | Required for remote Turso databases |
| `BIND_ADDR` | `0.0.0.0:3000` | Listen address. Use `127.0.0.1:3000` to keep it local-only |
| `PORT` | — | Used when `BIND_ADDR` is unset: binds `0.0.0.0:$PORT`. Container platforms such as Vercel set this (the `Dockerfile` sets `PORT=8080`) |
| `COOKIE_SECURE` | off | Set to `1` to add `Secure` to cookies. Also added automatically when `X-Forwarded-Proto: https` is present |
| `RUST_LOG` | `info` | Tracing filter |

## PWA behavior

- `/manifest.webmanifest` defines `AugustBerry - Baby Tracker`, standalone display, theme colours and simple SVG/PNG icons.
- `/sw.js` pre-caches the CSS, JavaScript, htmx, icon sprite, icons and the `/offline` page.
- Static assets are network-first with a cache fallback for offline. Navigations are network-first and **not cached**, because pages contain private logs. When offline, navigation shows the cached offline page.
- Starting timers works offline because timers run on the device. Finishing a timer saves it to the server; if the save fails, it is retried when the device is back online. Other logs need a connection and offline writes are not queued.

The service worker requires HTTPS (or `localhost`) to register.

## Deploy with Docker

```bash
docker build -t augustberry .
docker run --rm -p 3000:8080 -v augustberry-data:/data augustberry
```

The image listens on port 8080 (`PORT=8080`; override with `-e PORT=3000 -p 3000:3000` or `-e BIND_ADDR=0.0.0.0:3000`), runs as a non-root user, and stores its local database at `/data/huckleberry.db`. For a remote Turso database, pass `TURSO_DATABASE_URL` and `TURSO_AUTH_TOKEN`. Put the app behind HTTPS in production.

## Deploy on Vercel with Turso

Vercel builds the root `Dockerfile` as a container Function (Container Runtime, Beta) and routes all traffic to `$PORT` (8080 in the image; an unprivileged port so the non-root user can bind it). The container filesystem is ephemeral, so the database **must** be remote Turso — the server refuses to start on Vercel with a local `file:` database. The schema is created automatically on first boot, so a fresh Turso database needs no migration step.

```bash
# 1. Log in to both services (browser flows, once)
turso auth login
vercel login          # or: npm i -g vercel

# 2. Create a fresh remote database and get its URL + token
turso db create augustberry --location <nearest-id>   # optional; `turso db locations` lists IDs
turso db show augustberry --url                               # libsql://augustberry-<org>.turso.io
TURSO_URL=$(turso db show augustberry --url)
TURSO_TOKEN=$(turso db tokens create augustberry)

# 3. Create/link the Vercel project and set production env vars
vercel link           # creates a project for this directory
vercel env add TURSO_DATABASE_URL production --value "$TURSO_URL"
vercel env add TURSO_AUTH_TOKEN production --value "$TURSO_TOKEN"
vercel env add COOKIE_SECURE production --value 1
vercel env add PORT production --value 8080   # must match the port the server binds

# 4. Deploy
vercel deploy --prod
curl https://<your-deployment-url>/healthz   # expect: ok
```

Notes:

- On a new project Vercel detects the `Dockerfile` and selects the Container preset; if the project already exists with another framework, run `vercel project update --framework container --yes` first, then redeploy.
- Add the same variables to `preview` (with a separate Turso database/token) if you want preview deployments to work, or leave them unset so previews fail loudly instead of touching production data.
- Never commit the token: it lives only in `.env` locally and in Vercel env vars remotely. Rotate it with `turso db tokens create augustberry` if it leaks.
- Instances scale to zero when idle and get `SIGTERM` on scale-in (30s grace); the server shuts down gracefully on that signal. Sleeping/waking icons and timers are client-side, so serverless scale-in does not lose logged events — everything goes through Turso.

## Project layout

```
Cargo.toml
src/
  main.rs       startup, bind address, graceful shutdown
  db.rs         libSQL connection, schema and queries
  auth.rs       password hashing, sessions, families, invite codes
  domain.rs     time/unit formatting, SweetSpot logic, reports, timelines, insights
  web.rs        axum routes, handlers, validation, view models
templates/      minijinja HTML templates (compiled into the binary)
static/         CSS, JS, htmx, SVG sprite, manifest, service worker, icons
```

## Notes and limits

This is a bootstrap clone focused on the core tracking loop. It does not include:

- Berry / AI coach, paid professional sleep plans, or subscription billing
- push notifications or reminders
- photo attachments for milestones
- native widgets or app-store packages
- password reset, email verification, or account deletion
- offline log writes and conflict sync
- multi-server real-time updates (caregivers see changes on their next page load or htmx refresh)

Time zones use the browser's current UTC offset, not a named IANA zone, so historical logs can shift by an hour across daylight-saving changes. The content in **Insights** is general guidance, not medical advice.
