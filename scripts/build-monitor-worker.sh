#!/usr/bin/env bash
set -euo pipefail

if [[ -f Cargo.toml && -f wrangler.toml ]]; then
  bash ../scripts/build-rust-worker.sh .
else
  bash scripts/build-rust-worker.sh worker
fi
