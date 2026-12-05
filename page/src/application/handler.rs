use status_core::Config;
use worker::{console_error, Env, Method, Request, Response, Result};

use crate::adapters::cloudflare::{
    assets::serve_asset, d1::load_state, http::response, time::now_seconds,
};
use crate::render::render_page;

const CONFIG_JSON: &str = include_str!("../../../config/status.json");

pub(crate) async fn handle(request: Request, env: Env) -> Result<Response> {
    let path = request.path();
    let method = request.method();

    if method != Method::Get && method != Method::Head {
        return response("Method not allowed", 405, "text/plain; charset=utf-8");
    }

    if [
        "/assets/css/app.css",
        "/assets/js/app.js",
        "/assets/favicon/favicon.ico",
    ]
    .contains(&path.as_str())
    {
        return serve_asset(&env, &path).await;
    }

    match path.as_str() {
        "/health" => health(&env).await,
        "/health/ping" => response(
            r#"{"service":"status","status":"ok"}"#,
            200,
            "application/json; charset=utf-8",
        ),
        "/health/version" => response(
            &format!(
                r#"{{"service":"status","version":"{}"}}"#,
                env!("CARGO_PKG_VERSION")
            ),
            200,
            "application/json; charset=utf-8",
        ),
        "/api/data" => api_data(&env).await,
        "/" => match load_state(&env).await {
            Ok(state) => {
                let html = render_page(&load_config(), state.as_ref(), now_seconds());
                response(&html, 200, "text/html; charset=utf-8")
            }
            Err(error) => {
                console_error!("status page state read failed: {}", error);
                let html = render_page(&load_config(), None, now_seconds());
                response(&html, 200, "text/html; charset=utf-8")
            }
        },
        _ => response("Not found", 404, "text/plain; charset=utf-8"),
    }
}

fn load_config() -> Config {
    serde_json::from_str(CONFIG_JSON).expect("checked-in status config must be valid JSON")
}

async fn health(env: &Env) -> Result<Response> {
    match load_state(env).await {
        Ok(_) => response("ok", 200, "text/plain; charset=utf-8"),
        Err(error) => {
            console_error!("health check D1 read failed: {}", error);
            response("unavailable", 503, "text/plain; charset=utf-8")
        }
    }
}

async fn api_data(env: &Env) -> Result<Response> {
    let config = load_config();
    match load_state(env).await {
        Ok(Some(state)) => {
            let data = state.public_status(&config);
            let body = serde_json::to_string(&data).map_err(|error| {
                worker::Error::RustError(format!("could not serialize public status: {error}"))
            })?;
            response(&body, 200, "application/json; charset=utf-8")
        }
        Ok(None) => response(
            r#"{"error":"No data available yet"}"#,
            503,
            "application/json; charset=utf-8",
        ),
        Err(error) => {
            console_error!("status API state read failed: {}", error);
            response(
                r#"{"error":"Status data is temporarily unavailable"}"#,
                503,
                "application/json; charset=utf-8",
            )
        }
    }
}
