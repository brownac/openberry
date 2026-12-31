# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS build

WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src

# Commit SHA shown as version build metadata (optional; set by the release workflow).
ARG GIT_SHA=""
ENV OPENBERRY_GIT_SHA=$GIT_SHA
COPY templates ./templates
COPY static ./static
COPY locales ./locales

# Turn off fat LTO for container builds to keep build time reasonable.
ENV CARGO_PROFILE_RELEASE_LTO=false \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
RUN cargo build --release --locked

FROM debian:bookworm-slim

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates curl \
  && rm -rf /var/lib/apt/lists/* \
  && useradd --system --uid 10001 --home-dir /app --shell /usr/sbin/nologin app \
  && mkdir -p /app /data \
  && chown app:app /app /data

WORKDIR /app
COPY --from=build /src/target/release/openberry /usr/local/bin/openberry

# Vercel routes container traffic to $PORT; main.rs binds 0.0.0.0:$PORT when
# BIND_ADDR is unset. 8080 avoids needing a privileged port for the non-root
# user below. Override TURSO_DATABASE_URL with a remote libsql:// URL for
# durable storage (required on Vercel).
ENV PORT=8080 \
    TURSO_DATABASE_URL=file:/data/openberry.db \
    RUST_LOG=info

USER app
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD curl -fsS http://127.0.0.1:${PORT:-8080}/healthz || exit 1
CMD ["openberry"]
