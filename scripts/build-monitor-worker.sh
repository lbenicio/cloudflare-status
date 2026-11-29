#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd -- "$script_dir/.." && pwd)"

if [[ -f Cargo.toml && -f wrangler.toml ]]; then
  worker_dir="$PWD"
else
  worker_dir="$repo_root/worker"
fi

bash "$repo_root/scripts/build-rust-worker.sh" "$worker_dir"
