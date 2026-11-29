.PHONY: help version build-page build-monitor build-workers init-local-db dev-page dev-monitor

help:
	@printf '%s\n' \
	  'build-page      Build the status page Worker' \
	  'build-monitor   Build the scheduled monitor Worker' \
	  'build-workers   Build both Workers' \
	  'dev-page        Start the status page Worker locally' \
	  'dev-monitor     Start the scheduled monitor locally' \
	  'init-local-db   Apply monitor migrations to the local D1 database' \
	  'version         Print the workspace version'

version:
	cargo run --locked --package status-cli -- version

build-page:
	bash scripts/build-page-worker.sh

build-monitor:
	bash scripts/build-monitor-worker.sh

build-workers: build-page build-monitor

dev-page: init-local-db
	npx wrangler dev --config wrangler.toml

init-local-db:
	cd worker && npx wrangler d1 migrations apply status --local --config wrangler.toml --persist-to ../.wrangler/state

dev-monitor: init-local-db
	cd worker && npx wrangler dev --test-scheduled --config wrangler.toml --persist-to ../.wrangler/state
