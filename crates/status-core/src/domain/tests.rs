use super::*;
use crate::domain::state::NINETY_DAYS;
use std::collections::BTreeMap;

fn monitor() -> MonitorConfig {
    MonitorConfig {
        id: "api".into(),
        name: "API".into(),
        method: "GET".into(),
        target: "https://example.test".into(),
        tooltip: None,
        status_page_link: None,
        hide_latency_chart: false,
        expected_codes: None,
        timeout: None,
        certificate_expiry_warning_days: None,
        certificate_zone_name: None,
        headers: BTreeMap::new(),
        body: None,
        response_keyword: None,
        response_forbidden_keyword: None,
    }
}

#[test]
fn state_json_keeps_the_existing_d1_shape() {
    let state: MonitorState = serde_json::from_str(
            r#"{"version":1,"lastUpdate":5,"overallUp":1,"overallDown":0,"incident":{"api":[{"start":[4],"end":5,"error":["dummy"]}]},"latency":{"api":{"recent":[{"loc":"DFW","ping":42,"time":5}],"all":[]}}}"#,
        )
        .unwrap();
    assert_eq!(state.last_update, 5);
    let value = serde_json::to_value(state).unwrap();
    assert!(value["incident"]["api"][0].get("end").is_some());
    assert_eq!(value["latency"]["api"]["recent"][0]["loc"], "DFW");
}

#[test]
fn apply_result_opens_and_closes_incidents_and_tracks_latency() {
    let monitor = monitor();
    let mut state = MonitorState::initial();
    assert!(!state.apply_result(&monitor, MonitorResult::up(45), "DFW", 100));
    assert!(state.apply_result(&monitor, MonitorResult::down(500, "timeout"), "DFW", 160));
    assert_eq!(state.monitor_is_up("api"), Some(false));
    assert!(state.apply_result(&monitor, MonitorResult::up(40), "IAD", 220));
    assert_eq!(state.monitor_is_up("api"), Some(true));
    assert_eq!(state.incident["api"].len(), 2);
    assert_eq!(state.latency["api"].recent.len(), 3);
}

#[test]
fn apply_result_prunes_latency_and_incident_history() {
    let monitor = monitor();
    let mut state = MonitorState::initial();
    state.incident.insert(
        monitor.id.clone(),
        vec![
            Incident {
                start: vec![1],
                end: Some(2),
                error: vec!["old".into()],
            },
            Incident {
                start: vec![10],
                end: Some(11),
                error: vec!["dummy".into()],
            },
        ],
    );
    state.latency.insert(
        monitor.id.clone(),
        LatencySeries {
            recent: vec![LatencyRecord {
                loc: "DFW".into(),
                ping: 1,
                time: 1,
            }],
            all: vec![LatencyRecord {
                loc: "DFW".into(),
                ping: 1,
                time: 1,
            }],
        },
    );
    state.apply_result(&monitor, MonitorResult::up(2), "DFW", NINETY_DAYS + 100);
    assert!(state.incident["api"]
        .iter()
        .all(|i| i.end.unwrap_or(i64::MAX) >= 100));
    assert_eq!(state.latency["api"].recent.len(), 1);
    assert!(state.latency["api"].all.is_empty());
}

#[test]
fn public_status_uses_latest_incident_and_latency() {
    let monitor = monitor();
    let config = Config {
        monitors: vec![monitor],
        ..Config::default()
    };
    let mut state = MonitorState::initial();
    state.overall_up = 1;
    state.last_update = 123;
    state.apply_result(
        &config.monitors[0],
        MonitorResult::down(80, "unavailable"),
        "DFW",
        123,
    );
    let value = serde_json::to_value(state.public_status(&config)).unwrap();
    assert_eq!(value["updatedAt"], 123);
    assert_eq!(value["monitors"]["api"]["up"], false);
    assert_eq!(value["monitors"]["api"]["message"], "unavailable");
}

#[test]
fn monitor_timeouts_are_clamped() {
    let mut monitor = monitor();
    monitor.timeout = Some(0);
    assert_eq!(monitor.timeout_ms(), 1);
    monitor.timeout = Some(90_000);
    assert_eq!(monitor.timeout_ms(), 60_000);
}
