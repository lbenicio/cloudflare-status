#!/usr/bin/env bash
set -euo pipefail

node scripts/set-wrangler-d1-id.mjs
bash scripts/build-rust-worker.sh page
