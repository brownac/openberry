# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS build

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY templates ./templates
COPY static ./static

# Turn off fat LTO for container builds to keep build time reasonable.
ENV CARGO_PROFILE_RELEASE_LTO=false \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
RUN cargo build --release --locked

FROM debian:bookworm-slim

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates \
  && rm -rf /var/lib/apt/lists/* \
  && useradd --system --uid 10001 --home-dir /app --shell /usr/sbin/nologin app \
  && mkdir -p /app /data \
  && chown app:app /app /data

WORKDIR /app
COPY --from=build /src/target/release/augustberry /usr/local/bin/augustberry

# Vercel routes container traffic to $PORT; main.rs binds 0.0.0.0:$PORT when
# BIND_ADDR is unset. 8080 avoids needing a privileged port for the non-root
# user below. Override TURSO_DATABASE_URL with a remote libsql:// URL for
# durable storage (required on Vercel).
ENV PORT=8080 \
    TURSO_DATABASE_URL=file:/data/huckleberry.db \
    RUST_LOG=info

USER app
EXPOSE 8080
CMD ["augustberry"]
