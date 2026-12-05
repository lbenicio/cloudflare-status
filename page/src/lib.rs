use serde::Deserialize;
use status_core::{
    CertificateStatus, Config, Incident, LatencyRecord, MonitorConfig, MonitorState,
};
use std::fmt::Write as _;
use worker::{console_error, event, Context, Env, Fetcher, Method, Request, Response, Result};

const CONFIG_JSON: &str = include_str!("../../config/status.json");
const DAY: i64 = 86_400;

#[derive(Deserialize)]
struct StateRow {
    state_json: String,
}

#[event(fetch, respond_with_errors)]
pub async fn fetch(request: Request, env: Env, _ctx: Context) -> Result<Response> {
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
        "/api/data" => api_data(&env).await,
        "/" => match load_state(&env).await {
            Ok(state) => {
                let config = load_config();
                let html = render_page(&config, state.as_ref(), now_seconds());
                response(&html, 200, "text/html; charset=utf-8")
            }
            Err(error) => {
                console_error!("status page state read failed: {}", error);
                let config = load_config();
                let html = render_page(&config, None, now_seconds());
                response(&html, 200, "text/html; charset=utf-8")
            }
        },
        _ => response("Not found", 404, "text/plain; charset=utf-8"),
    }
}

fn load_config() -> Config {
    serde_json::from_str(CONFIG_JSON).expect("checked-in status config must be valid JSON")
}

async fn load_state(env: &Env) -> Result<Option<MonitorState>> {
    let db = env.d1("DB")?;
    let row = db
        .prepare("SELECT state_json FROM status WHERE id = ?1")
        .bind(&[wasm_bindgen::JsValue::from_f64(1.0)])?
        .first::<StateRow>(None)
        .await?;
    row.map(|row| serde_json::from_str(&row.state_json).map_err(Into::into))
        .transpose()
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

async fn serve_asset(env: &Env, path: &str) -> Result<Response> {
    let assets: Fetcher = env.assets("ASSETS")?;
    assets
        .fetch(format!("https://status-assets.invalid{path}"), None)
        .await
}

fn response(body: &str, status: u16, content_type: &str) -> Result<Response> {
    let mut response = Response::ok(body)?.with_status(status);
    let headers = response.headers_mut();
    headers.set("Content-Type", content_type)?;
    headers.set("Cache-Control", "no-store, max-age=0")?;
    headers.set("X-Content-Type-Options", "nosniff")?;
    headers.set("Referrer-Policy", "strict-origin-when-cross-origin")?;
    headers.set("Content-Security-Policy", "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; object-src 'none'; base-uri 'self'; frame-ancestors 'self'")?;
    Ok(response)
}

mod render;

use render::render_page;

fn now_seconds() -> i64 {
    worker::Date::now().as_millis() as i64 / 1000
}
