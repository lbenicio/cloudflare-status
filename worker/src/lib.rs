use status_core::Config;
use worker::{console_error, console_log, event, Env, Result, ScheduleContext, ScheduledEvent};

mod certificates;
mod monitoring;
mod notifications;
mod storage;
mod time;

#[cfg(test)]
use certificates::{host_matches, parse_rfc3339_ms_for_tests, url_encode};
#[cfg(test)]
use monitoring::{is_http_method, parse_host_port};

const CONFIG_JSON: &str = include_str!("../../config/status.json");

#[event(scheduled)]
pub async fn scheduled(_event: ScheduledEvent, env: Env, _context: ScheduleContext) {
    if let Err(error) = run_scheduled_check(env).await {
        console_error!("scheduled monitor failed: {}", error);
        panic!("scheduled monitor failed");
    }
}

async fn run_scheduled_check(env: Env) -> Result<()> {
    let config: Config = serde_json::from_str(CONFIG_JSON)
        .map_err(|error| worker::Error::RustError(format!("invalid status config: {error}")))?;
    let location = crate::notifications::worker_location()
        .await
        .unwrap_or_else(|| "UNK".to_string());
    let now = crate::time::now_seconds();
    let db = env.d1("DB")?;
    let mut state = crate::storage::read_state(&db).await?;
    let had_state = state.last_update > 0;
    let monitors_missing_data = config.monitors.iter().any(|monitor| {
        !state.incident.contains_key(&monitor.id)
            || !state.latency.contains_key(&monitor.id)
            || (monitor.certificate_expiry_warning_days.is_some()
                && !state.certificates.contains_key(&monitor.id))
    });
    state.overall_up = 0;
    state.overall_down = 0;
    let mut status_changed = false;
    let mut notification_state_changed = false;
    let mut certificate_cache = std::collections::BTreeMap::new();

    for monitor in &config.monitors {
        let result = crate::monitoring::check_monitor(monitor, &env, &mut certificate_cache).await;
        if result.up {
            state.overall_up += 1;
        } else {
            state.overall_down += 1;
        }

        let changed = state.apply_result(monitor, result.clone(), &location, now);
        status_changed |= changed;
        notification_state_changed |= crate::notifications::notify_if_configured(
            &config, monitor, &result, &mut state, &env, now,
        )
        .await;
        console_log!(
            "monitor check complete: id={}, up={}, latency_ms={}",
            monitor.id,
            result.up,
            result.ping
        );
    }

    let cooldown = config.state_write_cooldown_minutes.max(0) * 60 - 10;
    let should_write = status_changed
        || notification_state_changed
        || monitors_missing_data
        || !had_state
        || now - state.last_update >= cooldown.max(0);
    if should_write {
        state.last_update = now;
        crate::storage::write_state(&db, &state).await?;
    }
    console_log!(
        "scheduled check finished: colo={}, up={}, down={}, wrote_state={}",
        location,
        state.overall_up,
        state.overall_down,
        should_write
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_in_monitor_config_has_no_notifications_or_secrets() {
        let config: Config = serde_json::from_str(CONFIG_JSON).unwrap();
        assert_eq!(config.monitors.len(), 8);
        assert!(config.notification.is_none());
        let serialized = serde_json::to_string(&config).unwrap();
        assert!(!serialized.contains("APPRISE_RECIPIENT_URL"));
        assert!(!serialized.contains("CLOUDFLARE_API_TOKEN"));
    }

    #[test]
    fn validates_http_methods_and_parses_tcp_targets() {
        assert!(is_http_method("GET"));
        assert!(!is_http_method("TRACE"));
        assert_eq!(
            parse_host_port("example.com:443"),
            Some(("example.com".into(), 443))
        );
        assert_eq!(
            parse_host_port("[2001:db8::1]:443"),
            Some(("2001:db8::1".into(), 443))
        );
        assert_eq!(parse_host_port("example.com"), None);
    }

    #[test]
    fn matches_exact_and_wildcard_certificate_hosts_without_matching_apex() {
        assert!(host_matches("service.example.test", "service.example.test"));
        assert!(host_matches("*.example.test", "service.example.test"));
        assert!(!host_matches("*.example.test", "example.test"));
        assert!(!host_matches("example.test", "evil-example.test"));
    }

    #[test]
    fn percent_encodes_api_path_and_query_values() {
        assert_eq!(url_encode("zone id/one"), "zone%20id%2Fone");
    }

    #[test]
    fn parses_utc_certificate_expiry_dates() {
        assert_eq!(
            parse_rfc3339_ms_for_tests("1970-01-01T00:00:01Z"),
            Some(1000)
        );
        assert!(parse_rfc3339_ms_for_tests("bad date").is_none());
    }
}
