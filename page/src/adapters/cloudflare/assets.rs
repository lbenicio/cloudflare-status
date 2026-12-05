use worker::{Env, Fetcher, Response, Result};

pub(crate) async fn serve_asset(env: &Env, path: &str) -> Result<Response> {
    let assets: Fetcher = env.assets("ASSETS")?;
    assets
        .fetch(format!("https://status-assets.invalid{path}"), None)
        .await
}
