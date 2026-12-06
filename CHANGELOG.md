# Changelog

All notable changes to this project are documented here.

This changelog follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]


## [0.3.0] - 2026-12-06

### Added

- Add lightweight health endpoints to both status Workers.
- Monitor public web and API services through their `/health/ping` endpoints.
- Added the Rust `status-cli` version command, with `version` and `--version` aliases, plus a `make version` target.
- Added Make targets to build both Workers, start each Worker locally, and initialize the monitor's local D1 database.

### Changed

- Made scheduled monitor failures explicit: the Worker now logs failures and surfaces them as invocation errors instead of silently discarding the handler's `Result`.
- Switched the scheduled monitor to Cloudflare's Worker-native timer, avoiding the unsupported native `Instant::now()` implementation in WebAssembly.
- Removed the custom Node.js D1 lookup; each Worker now builds from its own Cloudflare build command and uses the D1 binding configured in Wrangler.
- Updated Rust Worker deployment commands to let Wrangler bundle the generated modules required by the `worker-build` output.
- Reused the shared Rust Worker build helper from both page and monitor build scripts, and removed obsolete npm Dependabot entries.
- Enabled `global_fetch_strictly_public` for the scheduled monitor so same-zone checks follow public Cloudflare routing.
- Converted the page Worker Wrangler configuration from JSONC to TOML.
- Updated the page Worker to serve CSS, JavaScript, and the favicon from the `public/assets/` subdirectories.

## [0.2.0] - 2026-11-29

### Changed

- Replaced the active Next.js page and TypeScript scheduled monitor with two Rust Cloudflare Workers sharing a Rust state and configuration crate.
- Kept the D1 status-state JSON shape compatible with the existing database so deployment does not require a data migration.
- Moved active public monitor and page settings into `config/status.json`.
- Archived the former Next.js app and its tests under `legacy/nextjs`; Cloudflare now builds the Rust page and scheduled monitor.
- Switched the page's CSS, JavaScript, and favicon delivery to the Workers static-assets binding.

### Added

- Added server-rendered status page and `/api/data` and `/health` endpoints in Rust.
- Added Rust scheduled checks for HTTP, HTTPS, TCP, response keywords, latency history, D1 retry, maintenance suppression, Apprise alerts, and Cloudflare edge-certificate expiry.
- Added zone-level certificate metadata caching for each scheduled invocation and persistent incident-notification state to support grace periods and recovery notifications.
- Added a Cargo workspace, Rust CI, Cargo Dependabot updates, and Cloudflare Workers Builds instructions.
