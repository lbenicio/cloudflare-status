use futures_util::future::{select, Either};
use futures_util::FutureExt;
use serde::Serialize;
use status_core::{Config, MonitorConfig, MonitorResult, MonitorState};
use std::time::Duration;
use wasm_bindgen::JsValue;
use worker::{AbortController, Delay, Env, Fetch, Headers, Method, Request, RequestInit, Result};

#[derive(Serialize)]
struct ApprisePayload<'a> {
    urls: &'a str,
    title: String,
    body: String,
    #[serde(rename = "type")]
    kind: &'static str,
    format: &'static str,
}

pub(super) async fn worker_location() -> Option<String> {
    let mut response = Fetch::Url("https://cloudflare.com/cdn-cgi/trace".parse().ok()?)
        .send()
        .await
        .ok()?;
    let body = response.text().await.ok()?;
    body.lines()
        .find_map(|line| line.strip_prefix("colo=").map(str::to_string))
}

pub(super) async fn notify_if_configured(
    config: &Config,
    monitor: &MonitorConfig,
    result: &MonitorResult,
    state: &mut MonitorState,
    env: &Env,
    now: i64,
) -> bool {
    let notified_start = state.notified_incidents.get(&monitor.id).copied();
    let suppressed = config.notification.as_ref().is_some_and(|notification| {
        notification
            .skip_notification_ids
            .iter()
            .any(|id| id == &monitor.id)
    }) || config
        .maintenances
        .iter()
        .any(|window| window.active_at(now) && window.applies_to(&monitor.id));

    if result.up && suppressed {
        return state.notified_incidents.remove(&monitor.id).is_some();
    }
    if suppressed {
        return false;
    }
    let Some(notification) = config.notification.as_ref() else {
        return false;
    };
    let Some(server) = notification.apprise_api_server.as_deref() else {
        return false;
    };
    let Ok(recipient) = env.secret("APPRISE_RECIPIENT_URL") else {
        return false;
    };
    if result.up {
        let Some(incident_start) = notified_start else {
            return false;
        };
        let outage_seconds = (now - incident_start).max(0);
        let payload = ApprisePayload {
            urls: &recipient.to_string(),
            title: format!("✅ {} is up", monitor.name),
            body: format!(
                "The service recovered after {} minutes.",
                outage_seconds / 60
            ),
            kind: "warning",
            format: "text",
        };
        if send_apprise(server, &payload).await.is_ok() {
            state.notified_incidents.remove(&monitor.id);
            true
        } else {
            false
        }
    } else {
        let incident_start = state
            .incident
            .get(&monitor.id)
            .and_then(|history| history.last())
            .and_then(|incident| incident.start.first())
            .copied()
            .unwrap_or(now);
        if notified_start == Some(incident_start) {
            return false;
        }
        let outage_seconds = (now - incident_start).max(0);
        let grace_seconds = notification.grace_period.unwrap_or(0).max(0) * 60;
        if outage_seconds < grace_seconds {
            return false;
        }
        let payload = ApprisePayload {
            urls: &recipient.to_string(),
            title: format!("🔴 {} is down", monitor.name),
            body: format!("The service is unavailable: {}", result.error),
            kind: "warning",
            format: "text",
        };
        if send_apprise(server, &payload).await.is_ok() {
            state
                .notified_incidents
                .insert(monitor.id.clone(), incident_start);
            true
        } else {
            false
        }
    }
}

async fn send_apprise(server: &str, payload: &ApprisePayload<'_>) -> Result<()> {
    let headers = Headers::new();
    headers.set("Content-Type", "application/json")?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_body(Some(JsValue::from_str(&serde_json::to_string(payload)?)));
    let request = Request::new_with_init(server, &init)?;
    let controller = AbortController::default();
    let signal = controller.signal();
    let fetch = Fetch::Request(request);
    let future = fetch.send_with_signal(&signal).fuse();
    futures_util::pin_mut!(future);
    let timer = Delay::from(Duration::from_secs(5)).fuse();
    futures_util::pin_mut!(timer);
    match select(future, timer).await {
        Either::Left((Ok(response), _)) if (200..=299).contains(&response.status_code()) => Ok(()),
        Either::Left((Ok(response), _)) => Err(worker::Error::RustError(format!(
            "Apprise returned HTTP {}",
            response.status_code()
        ))),
        Either::Left((Err(error), _)) => Err(error),
        Either::Right((_, _)) => {
            controller.abort();
            Err(worker::Error::RustError("Apprise request timed out".into()))
        }
    }
}
