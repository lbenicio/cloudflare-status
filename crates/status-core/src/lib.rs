use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const NINETY_DAYS: i64 = 90 * 24 * 60 * 60;
const TWELVE_HOURS: i64 = 12 * 60 * 60;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub page: PageConfig,
    #[serde(default)]
    pub state_write_cooldown_minutes: i64,
    #[serde(default)]
    pub monitors: Vec<MonitorConfig>,
    #[serde(default)]
    pub notification: Option<NotificationConfig>,
    #[serde(default)]
    pub maintenances: Vec<MaintenanceConfig>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageConfig {
    pub title: Option<String>,
    #[serde(default)]
    pub links: Vec<PageLink>,
    #[serde(default)]
    pub group: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageLink {
    pub link: String,
    pub label: String,
    #[serde(default)]
    pub highlight: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorConfig {
    pub id: String,
    pub name: String,
    pub method: String,
    pub target: String,
    pub tooltip: Option<String>,
    pub status_page_link: Option<String>,
    #[serde(default)]
    pub hide_latency_chart: bool,
    pub expected_codes: Option<Vec<u16>>,
    pub timeout: Option<u32>,
    pub certificate_expiry_warning_days: Option<i64>,
    pub certificate_zone_name: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
    pub response_keyword: Option<String>,
    pub response_forbidden_keyword: Option<String>,
}

impl MonitorConfig {
    pub fn timeout_ms(&self) -> u32 {
        self.timeout.unwrap_or(10_000).clamp(1, 60_000)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationConfig {
    pub apprise_api_server: Option<String>,
    pub time_zone: Option<String>,
    pub grace_period: Option<i64>,
    #[serde(default)]
    pub skip_notification_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceConfig {
    #[serde(default)]
    pub monitors: Vec<String>,
    pub title: Option<String>,
    pub body: String,
    pub start: i64,
    pub end: Option<i64>,
    pub color: Option<String>,
}

impl MaintenanceConfig {
    pub fn active_at(&self, now: i64) -> bool {
        now >= self.start && self.end.map(|end| now <= end).unwrap_or(true)
    }

    pub fn applies_to(&self, monitor_id: &str) -> bool {
        self.monitors.is_empty() || self.monitors.iter().any(|id| id == monitor_id)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateCheck {
    pub status: CertificateStatus,
    pub checked_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_remaining: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CertificateStatus {
    Valid,
    Warning,
    Invalid,
    Unavailable,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorState {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub last_update: i64,
    #[serde(default)]
    pub overall_up: u32,
    #[serde(default)]
    pub overall_down: u32,
    #[serde(default)]
    pub incident: BTreeMap<String, Vec<Incident>>,
    #[serde(default)]
    pub certificates: BTreeMap<String, CertificateCheck>,
    #[serde(default)]
    pub notified_incidents: BTreeMap<String, i64>,
    #[serde(default)]
    pub latency: BTreeMap<String, LatencySeries>,
}

impl MonitorState {
    pub fn initial() -> Self {
        Self {
            version: 1,
            ..Self::default()
        }
    }

    pub fn monitor_is_up(&self, monitor_id: &str) -> Option<bool> {
        self.incident
            .get(monitor_id)
            .and_then(|history| history.last())
            .map(|last| last.end.is_some())
    }

    pub fn apply_result(
        &mut self,
        monitor: &MonitorConfig,
        result: MonitorResult,
        location: &str,
        now: i64,
    ) -> bool {
        if let Some(certificate) = result.certificate.clone() {
            self.certificates.insert(monitor.id.clone(), certificate);
        }

        let history = self.incident.entry(monitor.id.clone()).or_default();
        if history.is_empty() {
            history.push(Incident {
                start: vec![now],
                end: Some(now),
                error: vec!["dummy".to_string()],
            });
        }

        let mut changed = false;
        let latest = history.last_mut().expect("initial incident exists");
        if result.up {
            if latest.end.is_none() {
                latest.end = Some(now);
                changed = true;
            }
        } else if latest.end.is_some() {
            history.push(Incident {
                start: vec![now],
                end: None,
                error: vec![result.error.clone()],
            });
            changed = true;
        } else {
            let current_reason = history
                .last()
                .and_then(|incident| incident.error.last())
                .map(String::as_str)
                .unwrap_or_default();
            if current_reason != result.error {
                let latest = history.last_mut().expect("incident exists");
                latest.start.push(now);
                latest.error.push(result.error.clone());
                changed = true;
            }
        }

        let incidents = self.incident.entry(monitor.id.clone()).or_default();
        incidents.retain(|incident| {
            incident
                .end
                .map(|end| end >= now - NINETY_DAYS)
                .unwrap_or(true)
        });
        if incidents.is_empty()
            || (incidents[0].start.first().copied().unwrap_or(now) > now - NINETY_DAYS
                && incidents[0].error.first().map(String::as_str) != Some("dummy"))
        {
            incidents.insert(
                0,
                Incident {
                    start: vec![now - NINETY_DAYS],
                    end: Some(now - NINETY_DAYS),
                    error: vec!["dummy".to_string()],
                },
            );
        }

        let latency = self.latency.entry(monitor.id.clone()).or_default();
        latency.all.clear();
        latency.recent.push(LatencyRecord {
            loc: location.to_string(),
            ping: result.ping,
            time: now,
        });
        latency
            .recent
            .retain(|record| record.time >= now - TWELVE_HOURS);
        changed
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Incident {
    pub start: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<i64>,
    pub error: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LatencySeries {
    #[serde(default)]
    pub recent: Vec<LatencyRecord>,
    #[serde(default)]
    pub all: Vec<LatencyRecord>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LatencyRecord {
    pub loc: String,
    pub ping: u32,
    pub time: i64,
}

#[derive(Clone, Debug)]
pub struct MonitorResult {
    pub ping: u32,
    pub up: bool,
    pub error: String,
    pub certificate: Option<CertificateCheck>,
}

impl MonitorResult {
    pub fn up(ping: u32) -> Self {
        Self {
            ping,
            up: true,
            error: String::new(),
            certificate: None,
        }
    }

    pub fn down(ping: u32, error: impl Into<String>) -> Self {
        Self {
            ping,
            up: false,
            error: error.into(),
            certificate: None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicStatus<'a> {
    pub up: u32,
    pub down: u32,
    pub updated_at: i64,
    pub monitors: BTreeMap<&'a str, PublicMonitorStatus<'a>>,
}

#[derive(Serialize)]
pub struct PublicMonitorStatus<'a> {
    pub up: bool,
    pub latency: u32,
    pub location: &'a str,
    pub message: &'a str,
}

impl MonitorState {
    pub fn public_status<'a>(&'a self, config: &'a Config) -> PublicStatus<'a> {
        let mut monitors = BTreeMap::new();
        for monitor in &config.monitors {
            let Some(incident) = self.incident.get(&monitor.id).and_then(|list| list.last()) else {
                continue;
            };
            let Some(latency) = self
                .latency
                .get(&monitor.id)
                .and_then(|series| series.recent.last())
            else {
                continue;
            };
            let is_up = incident.end.is_some();
            let message = if is_up {
                "OK"
            } else {
                incident
                    .error
                    .last()
                    .map(String::as_str)
                    .unwrap_or("Unknown")
            };
            monitors.insert(
                monitor.id.as_str(),
                PublicMonitorStatus {
                    up: is_up,
                    latency: latency.ping,
                    location: latency.loc.as_str(),
                    message,
                },
            );
        }
        PublicStatus {
            up: self.overall_up,
            down: self.overall_down,
            updated_at: self.last_update,
            monitors,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
