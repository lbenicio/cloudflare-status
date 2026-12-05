#[cfg(test)]
use status_core::Config;
use worker::{console_error, event, Env, ScheduleContext, ScheduledEvent};

mod adapters;
mod application;

#[cfg(test)]
use adapters::cloudflare::certificates::{host_matches, parse_rfc3339_ms_for_tests, url_encode};
#[cfg(test)]
use adapters::cloudflare::monitoring::{is_http_method, parse_host_port};

const CONFIG_JSON: &str = include_str!("../../config/status.json");

#[event(scheduled)]
pub async fn scheduled(_event: ScheduledEvent, env: Env, _context: ScheduleContext) {
    if let Err(error) = application::scheduled::run_scheduled_check(env).await {
        console_error!("scheduled monitor failed: {}", error);
        panic!("scheduled monitor failed");
    }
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
