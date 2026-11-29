# Cloudflare Status

A public status page and scheduled service monitor based on [UptimeFlare](https://github.com/lyc8503/UptimeFlare). The active application is written in Rust and runs as two Cloudflare Workers backed by one Cloudflare D1 database.

This repository is intended to be public. Treat tracked configuration, workflow output, build artifacts, and commit history as public information.

## What it does

- Checks configured HTTP, HTTPS, and TCP endpoints every minute.
- Supports request methods, headers, bodies, accepted response codes, timeouts, and response keyword checks.
- Tracks uptime incidents, recent latency, location, and optional Cloudflare edge certificate expiration.
- Serves a server-rendered status page, grouped services, maintenance notices, and a public JSON endpoint.
- Optionally sends status-change notifications through Apprise.
- Keeps the existing D1 state format so the Rust Workers can take over the existing database without a data migration.

## Architecture

```mermaid
flowchart LR
    Visitor[Visitor] --> Page[Status page Rust Worker]
    Page -->|read status| D1[(Cloudflare D1)]
    Page -->|static assets| Assets[Worker static assets]
    Cron[Scheduled Rust Worker<br/>every minute] -->|check| Targets[Configured HTTP / HTTPS / TCP targets]
    Cron -->|write status| D1
    Cron -->|optional alert| Apprise[Apprise server]
    Cron -->|optional TLS metadata| CFAPI[Cloudflare API]
```

| Worker | Responsibility | Wrangler config |
| --- | --- | --- |
| `status` | Serves `/`, `/api/data`, and `/health`. | [`wrangler.toml`](wrangler.toml) |
| `status-worker` | Performs checks, updates D1, and sends configured notifications. | [`worker/wrangler.toml`](worker/wrangler.toml) |

Both Workers use the `DB` D1 binding. The page Worker serves CSS and JavaScript through its `ASSETS` binding. The old Next.js implementation remains under [`legacy/nextjs`](legacy/nextjs) for migration reference and is not built or deployed.

## Repository layout

- `crates/status-core`: shared configuration, D1 state, uptime calculations, and public API models.
- `page`: Rust Worker for the page, API, and health endpoint.
- `worker`: Rust scheduled monitor Worker.
- `config/status.json`: public monitor and page configuration embedded in both Workers.
- `worker/migrations`: D1 schema migrations.
- `public`: page CSS, browser JavaScript, and other public assets.

## Requirements

For local development and builds:

- Rust stable with the `wasm32-unknown-unknown` target.
- `worker-build` 0.9.0. The build scripts install Rust and this tool when missing.
- Node.js 22 and npm 10.9.2 for Wrangler.
- Wrangler authentication for Cloudflare deployment. Local development uses Wrangler's local D1 storage.

## Local development

Start the page Worker from the repository root. Wrangler runs the Rust build hook and uses local D1 storage:

```sh
make dev-page
```

Wrangler builds the Rust page Worker and serves it locally. The page reads D1 state from the local Wrangler database; an empty database shows the first-run status state.

In another terminal, initialize local D1 migrations and start the scheduled Worker:

```sh
make dev-monitor
```

The monitor Worker uses Wrangler's scheduled-event development mode. Its local D1 state is kept under the repository's ignored `.wrangler/state` directory. Use `make init-local-db` to apply migrations without starting the Worker.

Useful checks:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo check --workspace --exclude status-cli --target wasm32-unknown-unknown --locked
```

Run `cargo fmt --all` to apply Rust formatting. The WebAssembly check excludes `status-cli`, which is a host-only utility; it validates both Worker crates and their shared library.

## Configure the page and monitors

Edit [`config/status.json`](config/status.json). This file is embedded in the Workers and is public source configuration.

`page` supports a title, header links, and ordered groups of monitor IDs. When groups are present, only monitors assigned to a group are shown on the status page; all configured monitors are still checked.

Each monitor uses a stable `id`, display `name`, `method`, and `target`. Keep IDs stable to retain historical state. Supported methods are standard HTTP methods and `TCP_PING`; `SSL_CERT` checks Cloudflare edge-certificate metadata. Additional options include:

- `expectedCodes`, `timeout`, `headers`, and `body` for HTTP checks.
- `responseKeyword` and `responseForbiddenKeyword` for response-body checks.
- `tooltip`, `statusPageLink`, and `hideLatencyChart` for page presentation.
- `certificateExpiryWarningDays` and `certificateZoneName` for TLS expiration warnings.
- `stateWriteCooldownMinutes` to limit routine D1 writes while still saving status changes immediately.

Use only endpoints and request data intended to be public. Do not put credentials, private endpoints, or credential-bearing URLs in this file. The monitor sends configured requests from Cloudflare's network.

`maintenances` contains ISO 8601 Unix timestamps in seconds (`start` and optional `end`), text, and optional monitor IDs. During active maintenance windows, status remains visible while matching alerts are suppressed.

## Notifications and runtime secrets

Notifications are disabled in the checked-in configuration. To enable Apprise, set `notification.appriseApiServer` to the public Apprise API endpoint and configure the recipient URL as the monitor Worker secret `APPRISE_RECIPIENT_URL`. The recipient URL may contain credentials and must never be committed or added as a plain Wrangler variable. `gracePeriod` delays the initial down alert; the monitor persists which incidents have already been notified so it can send a recovery alert and avoid duplicate down alerts.

For Cloudflare edge-certificate expiry checks, configure `CLOUDFLARE_API_TOKEN` as a secret on `status-worker`. Grant only the Cloudflare zone and certificate read permissions needed for the configured zone. The monitor caches certificate metadata for each zone during a scheduled invocation, so multiple monitors in one zone share the API lookup.

Add runtime secrets in the Cloudflare dashboard or with Wrangler, for example:

```sh
npx wrangler secret put CLOUDFLARE_API_TOKEN --config worker/wrangler.toml
npx wrangler secret put APPRISE_RECIPIENT_URL --config worker/wrangler.toml
```

Secrets belong to the monitor Worker runtime. They are separate from Cloudflare Workers Builds credentials used to build and deploy.

## Cloudflare setup and deployment

The checked-in setup uses a Cloudflare D1 database and state table named `status`, plus the custom page domain `status.lbenicio.dev`. The Cloudflare Worker names are `status` and `status-worker`. Default `workers.dev` and preview URLs are disabled in both checked-in Wrangler configs. The monitor Worker has no public route.

The scheduled monitor enables `global_fetch_strictly_public` so checks to public hosts in the same Cloudflare zone follow the public edge routing and security path.

Create the D1 database named `status` before building or deploying. Configure its name and UUID in both Wrangler configs. The UUID identifies the Cloudflare resource; it is not an API credential. Keep API tokens in Cloudflare's build settings or Worker secrets.

### Cloudflare Workers Builds

Connect this repository to two Cloudflare Workers and set `main` as each Worker's production branch. Set each dashboard configuration as follows:

| Worker | Base directory | Build command | Deploy command |
| --- | --- | --- | --- |
| Status page (`status`) | `/` | `bash scripts/build-page-worker.sh` | `npx wrangler deploy --no-bundle` |
| Scheduled monitor (`status-worker`) | `/worker` | `bash ../scripts/build-monitor-worker.sh` | `npx wrangler d1 migrations apply status --remote --config wrangler.toml && npx wrangler deploy --config wrangler.toml --no-bundle` |

For local builds, use `make build-page`, `make build-monitor`, or `make build-workers`. `make dev-page` and `make dev-monitor` start the Workers with Wrangler's local development runtime.

The page and monitor build scripts compile their Rust crates with `worker-build`. Wrangler reads the D1 database UUID and `DB` binding from the checked-in config; builds do not need to list D1 databases. Cloudflare Workers Builds still needs deployment credentials, and the monitor deployment identity must be allowed to apply D1 migrations and deploy that Worker.

Cloudflare Workers Builds controls these deployments; GitHub Actions in this repository only runs checks and does not create GitHub Environment deployment records. Disable Preview Builds unless they use isolated D1 resources. Keep `workers_dev` and `preview_urls` disabled so the page is served only on its custom domain.

The Rust build script installs the `wasm32-unknown-unknown` target and `worker-build` 0.9.0 when absent. The builder therefore needs network access to Rust's distribution server and crates.io. Cloudflare Workers Builds setup and troubleshooting are described in this section.

### Deploying with Wrangler locally

```sh
bash scripts/build-page-worker.sh
npx wrangler deploy --no-bundle
```

For the scheduled Worker, run these commands from `worker/`:

```sh
bash ../scripts/build-monitor-worker.sh
npx wrangler d1 migrations apply status --remote --config wrangler.toml
npx wrangler deploy --config wrangler.toml --no-bundle
```

Wrangler must be authenticated to the intended account. Verify the account, Worker name, route, and D1 database before deploying.

Show the workspace version with `make version`, `cargo run --locked --package status-cli -- version`, or `cargo run --locked --package status-cli -- --version`. After building the utility, `target/release/status-cli --version` prints the CLI name and version.

## Status API

`GET /api/data` returns the public current status as JSON with `up`, `down`, `updatedAt`, and per-monitor status, latency, location, and message. It is deliberately unauthenticated and returns `Cache-Control: no-store`.

`GET /health` checks that the page Worker can read D1 and returns `200` when available or `503` when D1 cannot be read. This is suitable for an external health monitor such as Uptime Kuma.

## CI and dependency updates

GitHub Actions runs Rust formatting, Clippy, native unit tests, WebAssembly checks, and Codecov coverage. These workflows validate code only; Cloudflare Workers Builds performs deployment. Dependabot updates Cargo dependencies and GitHub Actions.

## Security and privacy

This is a public-source repository. Review all configuration, logs, and generated browser assets as public. Monitor names, targets, response messages, availability, latency, and location can appear on the public status page or JSON API. Never commit tokens, passwords, secret Apprise URLs, private request headers, or internal targets.

For vulnerability reporting, follow [`SECURITY.md`](SECURITY.md). For contribution guidance, see [`CONTRIBUTING.md`](CONTRIBUTING.md). The project is licensed under GPL-3.0-only; see [`LICENSE.txt`](LICENSE.txt).
