# Security Policy

## Scope

This repository deploys a public Rust status page Worker and a scheduled Rust monitor Worker. They share Cloudflare D1 state. The monitor makes outbound HTTP/TCP and Cloudflare API requests and can optionally send alerts through Apprise.

The status page and `/api/data` are unauthenticated by design. They expose configured monitor names, availability, latency, locations, and short check messages. Treat monitor configuration, workflow logs, build output, and browser assets as public.

## Security expectations

- Never commit Cloudflare tokens, Apprise recipient URLs, passwords, private keys, local environment files, private endpoints, or credentials in request headers or bodies.
- Store runtime credentials as Cloudflare Worker secrets. Store build credentials in Cloudflare Workers Builds settings.
- Give the monitor Worker API token only the zone and certificate read permissions needed for its configured certificate checks.
- Keep monitor requests bounded by configured timeouts and only configure targets you control or are authorized to monitor.
- Keep GitHub Actions permissions limited to each job's needs. Pull request workflows must not receive deployment secrets.
- Keep D1 access bound to the single status-state row and do not expose raw D1 contents through public endpoints.

## Reporting

Use GitHub's private vulnerability reporting feature on the repository Security page when available. Otherwise, contact the maintainer through [GitHub](https://github.com/lbenicio) before sharing technical details publicly. Include the affected version or commit, impact, reproduction steps, and any safe mitigation advice. Do not include live secrets or unnecessary personal information.

## Scope notes

Public monitor names, configured public URLs, status, latency, check locations, and the public JSON endpoint are intentional. Disclosure of private endpoints, credentials, unrelated D1 data, or unauthorized deployment access is in scope. Cloudflare platform vulnerabilities should be reported to Cloudflare; unsafe application use of Cloudflare APIs and bindings remains in scope here.
