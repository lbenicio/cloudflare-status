mod charts;
mod history;
mod html;

use charts::{render_certificate, render_latency};
#[cfg(test)]
use history::overlap;
use history::{format_relative_time, render_history, uptime_percent};
use html::{escape_into, safe_link};

use status_core::{
    CertificateStatus, Config, Incident, LatencyRecord, MonitorConfig, MonitorState,
};
use std::fmt::Write as _;

const DAY: i64 = 86_400;

pub(super) fn render_page(config: &Config, state: Option<&MonitorState>, now: i64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn load_test_config() -> Config {
        serde_json::from_str(include_str!("../../../config/status.json"))
            .expect("checked-in status config should be valid")
    }

    #[test]
    fn public_configuration_is_valid_and_contains_expected_monitors() {
        let config = load_test_config();
        assert_eq!(config.monitors.len(), 11);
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
        let config = load_test_config();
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
