APP := status
BUMP ?=

.DEFAULT_GOAL := help

.PHONY: help validate fmt fmt-check lint build deploy migrate dev preview deps version clean release changelog

help: ## Show available targets
	@awk 'BEGIN {FS = ":.*##"} /^[a-zA-Z0-9_.-]+:.*##/ {printf "\033[36m%-18s\033[0m %s\n", $$1, $$2}' $(MAKEFILE_LIST)

version: ## Print the project version
	@python3 scripts/release.py --version

release: ## Prepare a patch, minor, or major release (make release BUMP=minor)
	@test -n "$(BUMP)" || { printf 'Usage: make release BUMP=patch|minor|major\n' >&2; exit 2; }
	@python3 scripts/release.py "$(BUMP)"

changelog: ## Create a missing CHANGELOG.md from Git tags and commit subjects
	@python3 scripts/release.py --bootstrap

CARGO ?= cargo
WRANGLER ?= npx --yes wrangler@4

.PHONY: test build-page build-monitor build-workers dev-page dev-monitor init-local-db migrate-remote

validate: fmt-check lint test build ## Run formatting, lint, tests, and both Worker builds

deps: ## Fetch locked Rust workspace dependencies
	$(CARGO) fetch --locked

fmt: ## Format Rust source files
	$(CARGO) fmt --all

fmt-check: ## Check Rust formatting without changing files
	$(CARGO) fmt --all -- --check

lint: ## Run Clippy across the Rust workspace
	$(CARGO) clippy --workspace --all-targets --locked -- -D warnings

test: ## Run Rust unit and integration tests
	$(CARGO) test --workspace --locked

build: build-workers ## Build the page and scheduled monitor Workers

build-page: ## Build the status page Worker
	bash scripts/build-page-worker.sh

build-monitor: ## Build the scheduled monitor Worker
	bash scripts/build-monitor-worker.sh

build-workers: build-page build-monitor ## Build both Cloudflare Workers

dev: dev-page ## Start the status page Worker locally

dev-page: init-local-db ## Start the status page Worker locally
	$(WRANGLER) dev --config wrangler.toml

dev-monitor: init-local-db ## Start the scheduled monitor Worker locally
	cd worker && $(WRANGLER) dev --test-scheduled --config wrangler.toml --persist-to ../.wrangler/state

preview: dev-page ## Preview the status page locally

migrate: ## Apply the monitor D1 migrations locally
	$(MAKE) migrate-local

migrate-local: ## Apply monitor migrations to local D1
	cd worker && $(WRANGLER) d1 migrations apply status --local --config wrangler.toml --persist-to ../.wrangler/state

migrate-remote: ## Apply monitor migrations to remote D1
	cd worker && $(WRANGLER) d1 migrations apply status --remote --config wrangler.toml

init-local-db: migrate-local ## Compatibility alias for local migration initialization

deploy: build-workers ## Migrate and deploy both Cloudflare Workers
	cd worker && $(WRANGLER) d1 migrations apply status --remote --config wrangler.toml
	$(WRANGLER) deploy --config wrangler.toml
	cd worker && $(WRANGLER) deploy --config wrangler.toml

clean: ## Remove generated Worker builds, local state, and Rust targets
	rm -rf page/build worker/build .wrangler
	$(CARGO) clean
