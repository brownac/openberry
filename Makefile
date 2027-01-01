SHELL := /bin/bash
.DEFAULT_GOAL := help
export PATH := $(HOME)/.cargo/bin:$(PATH)

.PHONY: help run dev build check test test-e2e clean version

help: ## Show available targets
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) \
		| awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-8s\033[0m %s\n", $$1, $$2}'

run: ## Run the app on BIND_ADDR (default 0.0.0.0:3000); loads .env if present
	@set -a; [ ! -f .env ] || . ./.env; set +a; cargo run

dev: ## Run with hot reload (backend rebuilds and restarts, browser reloads on changes)
	@set -a; [ ! -f .env ] || . ./.env; set +a; \
	WATCH_PIDS=; \
	if [ -x node_modules/.bin/esbuild ]; then npm run watch:js & WATCH_PIDS="$$WATCH_PIDS $$!"; fi; \
	if [ -x node_modules/.bin/sass ]; then npm run watch:css & WATCH_PIDS="$$WATCH_PIDS $$!"; fi; \
	trap 'kill $$WATCH_PIDS 2>/dev/null || true' EXIT INT TERM; \
	DEV_RELOAD=1 cargo run

build: ## Build the release binary
	cargo build --release

check: ## Type-check the Rust code
	cargo check

test: ## Run unit tests
	cargo test

test-e2e: ## Run headless browser smoke tests (Playwright)
	npm run test:e2e

clean: ## Remove build output and the local database
	rm -rf target openberry.db openberry.db-shm openberry.db-wal

version: ## Print a new timestamp version (UTC) for Cargo.toml
	@date -u +%Y.%-m.%-d-%H%MZ
