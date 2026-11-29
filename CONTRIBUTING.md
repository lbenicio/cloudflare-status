# Contributing

Thanks for considering a contribution. Please follow the [Code of Conduct](CODE_OF_CONDUCT.md). Report security issues privately using [SECURITY.md](SECURITY.md), not a public issue.

## Before opening a pull request

- Keep monitor targets and page content intentional; they can be public.
- Do not commit API tokens, Apprise recipient URLs, environment files, Terraform state, private endpoints, or credentials in request headers and bodies.
- Keep Cloudflare credentials in Workers Builds settings or Worker runtime secrets as described in the [deployment guide](README.md#cloudflare-setup-and-deployment).
- Run relevant checks from the repository root:

  ```sh
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace --locked
  cargo check --workspace --target wasm32-unknown-unknown
  ```

- Use `cargo fmt --all` to apply formatting. `cargo clippy --workspace --all-targets -- -D warnings` reports lint issues.

The repository has two Rust Workers and a shared state crate. Changes to `config/status.json`, `crates/status-core/`, or D1 state affect both Workers and should be reviewed with both build paths in mind. The previous Next.js implementation is archived under `legacy/nextjs`; do not add active features there.
