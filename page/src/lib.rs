mod adapters;
mod application;
pub(crate) mod render;

use worker::{event, Context, Env, Request, Response, Result};

#[event(fetch, respond_with_errors)]
pub async fn fetch(request: Request, env: Env, _ctx: Context) -> Result<Response> {
    application::handler::handle(request, env).await
}
