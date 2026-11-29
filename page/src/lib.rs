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

fn render_page(config: &Config, state: Option<&MonitorState>, now: i64) -> String {
    let title = config.page.title.as_deref().unwrap_or("Service status");
    let mut html = String::with_capacity(64_000);
    html.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"color-scheme\" content=\"light dark\"><meta name=\"description\" content=\"Live service status and recent availability history.\"><title>");
    escape_into(&mut html, title);
    html.push_str("</title><link rel=\"icon\" href=\"/assets/favicon/favicon.ico\"><link rel=\"stylesheet\" href=\"/assets/css/app.css\"><script defer src=\"/assets/js/app.js\"></script></head><body><a class=\"skip-link\" href=\"#services\">Skip to services</a><div class=\"shell\"><header class=\"topbar\"><a class=\"brand\" href=\"/\" aria-label=\"Status home\"><span class=\"brand-mark\" aria-hidden=\"true\">C</span><span>CLOUDFLARE STATUS</span></a><nav class=\"nav\" aria-label=\"Page links\">");
    for link in &config.page.links {
        if !safe_link(&link.link) {
            continue;
        }
        let class = if link.highlight {
            "nav-link nav-link-highlight"
        } else {
            "nav-link"
        };
        html.push_str("<a class=\"");
        html.push_str(class);
        html.push_str("\" href=\"");
        escape_into(&mut html, &link.link);
        html.push_str("\" rel=\"noreferrer\">");
        escape_into(&mut html, &link.label);
        html.push_str("</a>");
    }
    html.push_str("<button class=\"theme-toggle\" type=\"button\" data-theme-toggle aria-label=\"Toggle color theme\" title=\"Toggle color theme\"><span aria-hidden=\"true\">◐</span></button></nav></header><main><section class=\"hero\"><div><p class=\"eyebrow\">SYSTEM STATUS</p><h1>");
    escape_into(&mut html, title);
    html.push_str("</h1><p class=\"hero-copy\">Current availability and recent performance for the services I run.</p></div><p class=\"updated\" data-updated>");
    if let Some(state) = state {
        if state.last_update > 0 {
            html.push_str("Updated ");
            escape_into(&mut html, &format_relative_time(state.last_update, now));
        } else {
            html.push_str("Waiting for the first monitor run");
        }
    } else {
        html.push_str("Status data is temporarily unavailable");
    }
    html.push_str("</p></section>");

    let active_maintenance: Vec<_> = config
        .maintenances
        .iter()
        .filter(|maintenance| maintenance.active_at(now))
        .collect();
    for maintenance in active_maintenance {
        html.push_str("<aside class=\"maintenance\" role=\"status\"><span class=\"maintenance-icon\" aria-hidden=\"true\">⚠</span><div><strong>");
        escape_into(
            &mut html,
            maintenance
                .title
                .as_deref()
                .unwrap_or("Scheduled maintenance"),
        );
        html.push_str("</strong><p>");
        escape_into(&mut html, &maintenance.body);
        html.push_str("</p></div></aside>");
    }

    let (up, down) = state
        .map(|state| (state.overall_up, state.overall_down))
        .unwrap_or((0, 0));
    let summary_state = if state.is_none() {
        "unavailable"
    } else if down > 0 {
        "down"
    } else if up == 0 {
        "pending"
    } else {
        "up"
    };
    let (headline, summary) = match summary_state {
        "up" => (
            "All systems operational",
            "Every monitored service is responding normally.",
        ),
        "down" => (
            "Some services are experiencing issues",
            "We are investigating service interruptions.",
        ),
        "pending" => (
            "Waiting for monitor data",
            "The first scheduled check has not been recorded yet.",
        ),
        _ => (
            "Status data unavailable",
            "The status database could not be read. Please try again soon.",
        ),
    };
    html.push_str("<section class=\"summary\" data-status=\"");
    html.push_str(summary_state);
    html.push_str("\"><span class=\"summary-indicator\" aria-hidden=\"true\"></span><div class=\"summary-message\"><h2>");
    html.push_str(headline);
    html.push_str("</h2><p>");
    html.push_str(summary);
    html.push_str("</p></div><div class=\"summary-counts\"><span><b>");
    let _ = write!(html, "{up}");
    html.push_str("</b> operational</span><span><b>");
    let _ = write!(html, "{down}");
    html.push_str("</b> affected</span></div></section><section class=\"services-section\" id=\"services\"><div class=\"section-heading\"><div><p class=\"eyebrow\">MONITORED SERVICES</p><h2>Service health</h2></div><span class=\"service-count\">");
    let visible_count = if config.page.group.is_empty() {
        config.monitors.len()
    } else {
        config
            .monitors
            .iter()
            .filter(|monitor| {
                config
                    .page
                    .group
                    .values()
                    .any(|ids| ids.iter().any(|id| id == &monitor.id))
            })
            .count()
    };
    let _ = write!(html, "{visible_count} services");
    html.push_str("</span></div><div class=\"services\">");

    if config.monitors.is_empty() {
        html.push_str("<p class=\"empty\">No services are configured yet.</p>");
    }
    if config.page.group.is_empty() {
        for monitor in &config.monitors {
            render_monitor(&mut html, monitor, state, now, &config.maintenances);
        }
    } else {
        for (group, ids) in &config.page.group {
            let monitors: Vec<_> = ids
                .iter()
                .filter_map(|id| config.monitors.iter().find(|monitor| &monitor.id == id))
                .collect();
            if monitors.is_empty() {
                continue;
            }
            html.push_str("<section class=\"service-group\" aria-label=\"");
            escape_into(&mut html, group);
            html.push_str("\"><h3>");
            escape_into(&mut html, group);
            html.push_str("</h3>");
            for monitor in monitors {
                render_monitor(&mut html, monitor, state, now, &config.maintenances);
            }
            html.push_str("</section>");
        }
    }

    html.push_str("</div></section></main><footer><span>Live status · updated every few minutes</span><a href=\"https://github.com/lbenicio/uptimeflare\" rel=\"noreferrer\">Cloudflare Status</a></footer></div></body></html>");
    html
}

fn render_monitor(
    html: &mut String,
    monitor: &MonitorConfig,
    state: Option<&MonitorState>,
    now: i64,
    maintenances: &[status_core::MaintenanceConfig],
) {
    let incident = state
        .and_then(|state| state.incident.get(&monitor.id))
        .and_then(|history| history.last());
    let latency = state.and_then(|state| state.latency.get(&monitor.id));
    let current_status = incident.map(|incident| incident.end.is_some());
    let maintenance = maintenances
        .iter()
        .any(|window| window.active_at(now) && window.applies_to(&monitor.id));
    let state_name = if maintenance {
        "maintenance"
    } else {
        match current_status {
            Some(true) => "up",
            Some(false) => "down",
            None => "pending",
        }
    };
    let state_label = match state_name {
        "up" => "Operational",
        "down" => "Unavailable",
        "maintenance" => "Maintenance",
        _ => "Awaiting data",
    };

    html.push_str("<article class=\"service-card\" id=\"");
    escape_into(html, &monitor.id);
    html.push_str("\" data-service data-status=\"");
    html.push_str(state_name);
    html.push_str("\"><div class=\"service-head\"><div class=\"service-title-group\"><span class=\"service-dot\" aria-hidden=\"true\"></span><div><h3>");
    if let Some(link) = monitor
        .status_page_link
        .as_deref()
        .filter(|link| safe_link(link))
    {
        html.push_str("<a href=\"");
        escape_into(html, link);
        html.push_str("\" target=\"_blank\" rel=\"noreferrer\">");
        escape_into(html, &monitor.name);
        html.push_str("</a>");
    } else {
        escape_into(html, &monitor.name);
    }
    html.push_str("</h3>");
    if let Some(tooltip) = &monitor.tooltip {
        html.push_str("<p class=\"service-description\">");
        escape_into(html, tooltip);
        html.push_str("</p>");
    }
    html.push_str("</div></div><div class=\"service-state\"><span class=\"state-pill\">");
    html.push_str(state_label);
    html.push_str("</span>");
    if monitor.certificate_expiry_warning_days.is_some() {
        render_certificate(
            html,
            state.and_then(|state| state.certificates.get(&monitor.id)),
        );
    }
    html.push_str("</div></div>");

    if incident.is_some() {
        let uptime = uptime_percent(incident_list(state, &monitor.id), now);
        html.push_str("<div class=\"uptime-line\"><span>90-day uptime</span><strong>");
        match uptime {
            Some(percent) => {
                let _ = write!(html, "{percent:.2}%");
            }
            None => html.push_str("No data"),
        }
        html.push_str("</strong></div>");
        render_history(html, &monitor.name, incident_list(state, &monitor.id), now);
    } else {
        html.push_str("<div class=\"empty-history\">No monitor history is available yet.</div>");
    }

    if !monitor.hide_latency_chart {
        render_latency(
            html,
            latency
                .map(|series| series.recent.as_slice())
                .unwrap_or_default(),
        );
    }
    html.push_str("</article>");
}

fn incident_list<'a>(state: Option<&'a MonitorState>, monitor_id: &str) -> &'a [Incident] {
    state
        .and_then(|state| state.incident.get(monitor_id))
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn uptime_percent(incidents: &[Incident], now: i64) -> Option<f64> {
    let first = incidents.first()?.start.first().copied()?;
    let monitored = (now - first).max(1) as f64;
    let down = incidents
        .iter()
        .map(|incident| {
            (incident.end.unwrap_or(now).min(now) - incident.start.first().copied().unwrap_or(now))
                .max(0) as f64
        })
        .sum::<f64>();
    Some(((monitored - down) / monitored * 100.0).clamp(0.0, 100.0))
}

fn render_history(html: &mut String, monitor_name: &str, incidents: &[Incident], now: i64) {
    let today = now.div_euclid(DAY) * DAY;
    let monitored_from = incidents
        .first()
        .and_then(|item| item.start.first())
        .copied()
        .unwrap_or(now);
    html.push_str("<div class=\"history-heading\"><span>90-day history</span><span><span>90 days ago</span><span>Today</span></span></div><div class=\"history-bars\" role=\"img\" aria-label=\"");
    escape_into(html, monitor_name);
    html.push_str(" 90-day uptime history\">");
    for ago in (0..90).rev() {
        let start = today - ago * DAY;
        let end = start + DAY;
        let monitored = overlap(start, end, monitored_from, now);
        let mut down = 0;
        for incident in incidents {
            let start_at = incident.start.first().copied().unwrap_or(now);
            let end_at = incident.end.unwrap_or(now);
            down += overlap(start, end, start_at, end_at);
        }
        let percent = if monitored == 0 {
            None
        } else {
            Some(((monitored - down).max(0) as f64 / monitored as f64 * 100.0).clamp(0.0, 100.0))
        };
        let label = format!(
            "{}: {}",
            format_date(start),
            percent
                .map(|value| format!("{value:.2}% uptime"))
                .unwrap_or_else(|| "no data".into())
        );
        let status = match percent {
            Some(value) if value >= 99.999 => "good",
            Some(value) if value > 0.0 => "partial",
            Some(_) => "bad",
            None => "empty",
        };
        html.push_str("<span class=\"day-bar\" data-state=\"");
        html.push_str(status);
        html.push_str("\" title=\"");
        escape_into(html, &label);
        html.push_str("\" aria-label=\"");
        escape_into(html, &label);
        html.push_str("\"></span>");
    }
    html.push_str("</div>");
}

fn render_latency(html: &mut String, records: &[LatencyRecord]) {
    html.push_str("<div class=\"latency-heading\"><span>Response time</span><span>Recent 12 hours</span></div>");
    if records.is_empty() {
        html.push_str("<p class=\"latency-empty\">No response time data available.</p>");
        return;
    }
    let max = records
        .iter()
        .map(|record| record.ping)
        .max()
        .unwrap_or(1)
        .max(1) as f64;
    let points = records
        .iter()
        .enumerate()
        .map(|(index, record)| {
            let x = if records.len() == 1 {
                0.0
            } else {
                index as f64 * 100.0 / (records.len() - 1) as f64
            };
            let y = 38.0 - (record.ping as f64 / max * 32.0);
            format!("{x:.2},{y:.2}")
        })
        .collect::<Vec<_>>()
        .join(" ");
    let last = records.last().unwrap();
    html.push_str("<div class=\"latency-chart\"><svg viewBox=\"0 0 100 42\" preserveAspectRatio=\"none\" role=\"img\" aria-label=\"");
    let _ = write!(
        html,
        "Response time over the last 12 hours, latest {} milliseconds",
        last.ping
    );
    html.push_str("\"><path class=\"chart-grid\" d=\"M0 6H100 M0 22H100 M0 38H100\"/><polyline class=\"chart-line\" points=\"");
    html.push_str(&points);
    html.push_str("\"/></svg><div class=\"chart-latest\"><strong>");
    let _ = write!(html, "{} ms", last.ping);
    html.push_str("</strong><span>latest · ");
    escape_into(html, &last.loc);
    html.push_str("</span></div></div>");
}

fn render_certificate(html: &mut String, certificate: Option<&status_core::CertificateCheck>) {
    let (status, label, detail) = match certificate {
        Some(cert) => match cert.status {
            CertificateStatus::Valid => (
                "valid",
                "TLS",
                cert.days_remaining
                    .map(|days| format!("Certificate valid, expires in {days} days"))
                    .unwrap_or_else(|| "Certificate valid".into()),
            ),
            CertificateStatus::Warning => (
                "warning",
                "TLS",
                cert.days_remaining
                    .map(|days| format!("Certificate expires in {days} days"))
                    .unwrap_or_else(|| "Certificate expiry is approaching".into()),
            ),
            CertificateStatus::Invalid => (
                "invalid",
                "TLS",
                cert.error
                    .clone()
                    .unwrap_or_else(|| "Certificate is invalid".into()),
            ),
            CertificateStatus::Unavailable => (
                "unavailable",
                "TLS",
                cert.error
                    .clone()
                    .unwrap_or_else(|| "Certificate check unavailable".into()),
            ),
        },
        None => ("pending", "TLS", "Certificate check pending".into()),
    };
    html.push_str("<span class=\"certificate\" data-certificate=\"");
    html.push_str(status);
    html.push_str("\" title=\"");
    escape_into(html, &detail);
    html.push_str("\" aria-label=\"");
    escape_into(html, &detail);
    html.push_str("\">");
    html.push_str(label);
    html.push_str("</span>");
}

fn overlap(start_a: i64, end_a: i64, start_b: i64, end_b: i64) -> i64 {
    (end_a.min(end_b) - start_a.max(start_b)).max(0)
}

fn format_date(timestamp: i64) -> String {
    let z = timestamp.div_euclid(DAY) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 }.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn format_relative_time(timestamp: i64, now: i64) -> String {
    let minutes = (now - timestamp).max(0) / 60;
    if minutes < 1 {
        "just now".into()
    } else if minutes < 60 {
        format!("{minutes} min ago")
    } else if minutes < 24 * 60 {
        format!("{} hr ago", minutes / 60)
    } else {
        format!("{} days ago", minutes / (24 * 60))
    }
}

fn now_seconds() -> i64 {
    (worker::Date::now().as_millis() / 1000) as i64
}

fn safe_link(link: &str) -> bool {
    link.starts_with("https://") || link.starts_with("http://") || link.starts_with("mailto:")
}

fn escape_into(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            _ => output.push(character),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_configuration_is_valid_and_contains_expected_monitors() {
        let config = load_config();
        assert_eq!(config.monitors.len(), 8);
        assert_eq!(config.page.title.as_deref(), Some("lbenicio status page"));
        assert!(config.notification.is_none());
    }

    #[test]
    fn html_escapes_configured_values_and_rejects_script_links() {
        let mut output = String::new();
        escape_into(&mut output, "<script>alert('x')</script>");
        assert_eq!(output, "&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;");
        assert!(!safe_link("javascript:alert(1)"));
        assert!(safe_link("https://example.test"));
    }

    #[test]
    fn page_contains_status_routes_and_configured_service_names() {
        let config = load_config();
        let state = MonitorState::initial();
        let html = render_page(&config, Some(&state), 100);
        assert!(html.contains("About me"));
        assert!(html.contains("Waiting for monitor data"));
        assert!(html.contains("/assets/css/app.css"));
        assert!(html.contains("/assets/js/app.js"));
        assert!(html.contains("/assets/favicon/favicon.ico"));
    }

    #[test]
    fn daily_uptime_overlap_is_clamped() {
        assert_eq!(overlap(0, 10, 5, 15), 5);
        assert_eq!(overlap(0, 10, 10, 20), 0);
    }
}
