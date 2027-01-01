# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS build

WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./

# Turn off fat LTO for container builds to keep build time reasonable.
ENV CARGO_PROFILE_RELEASE_LTO=false \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16

# Compile all dependencies in their own layer, against an empty main.rs. A later
# change to src/, templates/, static/ or locales/ reuses this layer instead of
# recompiling the dependency tree.
RUN mkdir -p src \
  && echo 'fn main() {}' > src/main.rs \
  && cargo build --release --locked \
  && rm -rf src target/release/openberry target/release/deps/openberry*

# Commit SHA shown as version build metadata (optional; set by the main build
# workflow).
ARG GIT_SHA=""
ENV OPENBERRY_GIT_SHA=$GIT_SHA
COPY src ./src
COPY templates ./templates
COPY static ./static
COPY locales ./locales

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

# Container platforms route traffic to $PORT; main.rs binds 0.0.0.0:$PORT when
# BIND_ADDR is unset. 8080 avoids needing a privileged port for the non-root
# user below. Set TURSO_DATABASE_URL to a remote libsql:// URL for hosts with
# an ephemeral filesystem, and set OPENBERRY_REQUIRE_REMOTE_DB=1 there.
ENV PORT=8080 \
    TURSO_DATABASE_URL=file:/data/openberry.db \
    RUST_LOG=info

USER app
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD curl -fsS http://127.0.0.1:${PORT:-8080}/healthz || exit 1
CMD ["openberry"]
