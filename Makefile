.PHONY: version

version:
	cargo run --locked --package status-cli -- version
