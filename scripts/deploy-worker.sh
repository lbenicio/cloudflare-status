#!/usr/bin/env bash
set -euo pipefail

project_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
wrangler=(npx --yes wrangler@4)
config="$project_root/worker/wrangler.toml"

"${wrangler[@]}" d1 migrations apply status --remote --config "$config"
"${wrangler[@]}" deploy --config "$config"
